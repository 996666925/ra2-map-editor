//! Bounded still/animated raster decoding using the pinned engine's parsers.
//!
//! A picture keeps its source and one sequential compositor, never a vector of
//! decoded frames. The backend must also budget the sum of `retained_bytes()`
//! for concurrently retained pictures (for example the main art and its mask).
use ra2_map_i18n::tr;

use super::PreviewLimits;
use crate::picture_input;
use anyhow::{Context, Result, bail, ensure};
use vera20k_core::assets::{
    pcx_file::PcxFile,
    picture_file::{FrameStream, PictureHeader},
};

const INPUT_BYTES_MAX: usize = 32 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RasterFrame {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
    /// Empty for truecolor output (including the engine's expanded PNG/WebP).
    pub indices: Vec<u8>,
    pub count: usize,
    pub index: usize,
    /// File timing, including zero; playback policy belongs to the UI.
    pub delay_ms: Option<u32>,
    pub embedded_palette: bool,
}

pub(super) fn decode_pcx(
    bytes: &[u8],
    index: usize,
    color_key: bool,
    limits: PreviewLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<RasterFrame> {
    check(cancelled)?;
    check_input(bytes, limits)?;
    ensure!(
        index == 0,
        tr!(preview.pcx_frame_index_out_range_1, index = index)
    );
    ensure!(
        limits.max_frames >= 1,
        tr!(preview.pcx_frame_count_exceeds_limit)
    );
    let header = bytes
        .get(..128)
        .context(tr!(preview.incomplete_pcx_header))?;
    ensure!(
        header[0] == 0x0a && header[2] == 1 && header[3] == 8,
        tr!(preview.unsupported_pcx_header)
    );
    let word = |offset: usize| u16::from_le_bytes([header[offset], header[offset + 1]]);
    let width = word(8)
        .checked_sub(word(4))
        .and_then(|value| value.checked_add(1))
        .context(tr!(preview.invalid_pcx_width))?;
    let height = word(10)
        .checked_sub(word(6))
        .and_then(|value| value.checked_add(1))
        .context(tr!(preview.invalid_pcx_height))?;
    let size = [u32::from(width), u32::from(height)];
    let rgba_bytes = canvas_bytes(size, limits)?;
    let planes = usize::from(header[65]);
    ensure!(
        planes == 1 || planes == 3,
        tr!(preview.single_plane_three_plane_pcx_images)
    );
    let stride = usize::from(word(66));
    ensure!(
        stride >= usize::from(width),
        tr!(preview.invalid_pcx_row_stride)
    );
    let scan_bytes = stride
        .checked_mul(planes)
        .and_then(|value| value.checked_mul(usize::from(height)))
        .context(tr!(preview.pcx_scanline_size_overflow))?;
    // Count padded scanlines, not just visible pixels. The engine tolerates a
    // final run crossing the end and truncates it, hence an extra 63 bytes.
    let peak_bytes = bytes
        .len()
        .checked_add(scan_bytes)
        .and_then(|value| value.checked_add(63))
        .and_then(|value| value.checked_add(rgba_bytes / 4 * planes))
        .and_then(|value| value.checked_add(rgba_bytes))
        .context(tr!(preview.pcx_memory_budget_overflow))?;
    ensure!(
        peak_bytes <= limits.max_cached_bytes,
        tr!(preview.pcx_scanlines_pixels_exceed_cache_limit)
    );
    check(cancelled)?;
    let pcx = PcxFile::from_bytes_bounded(bytes, scan_bytes)?;
    check(cancelled)?;
    let embedded_palette = pcx.is_indexed();
    let mut rgba = pcx.to_rgba(None);
    ensure!(
        rgba.len() == rgba_bytes,
        tr!(preview.decoded_pcx_dimensions_do_not_match)
    );
    // Index zero is not implicitly transparent. PCX uses its own full-range
    // palette, and the optional key applies equally to indexed and RGB files.
    for row in rgba.chunks_exact_mut(usize::from(width) * 4) {
        check(cancelled)?;
        if color_key {
            for pixel in row.as_chunks_mut::<4>().0.iter_mut() {
                if pixel[..3] == [255, 0, 255] {
                    pixel[3] = 0;
                }
            }
        }
    }
    check(cancelled)?;
    Ok(RasterFrame {
        size,
        rgba,
        indices: if embedded_palette {
            pcx.pixels
        } else {
            Vec::new()
        },
        count: 1,
        index: 0,
        delay_ms: None,
        embedded_palette,
    })
}

#[cfg(test)]
thread_local! {
    pub(crate) static STREAM_CONSTRUCTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn new_engine_stream(bytes: &[u8]) -> Result<FrameStream<'_>> {
    #[cfg(test)]
    STREAM_CONSTRUCTIONS.with(|count| count.set(count.get() + 1));
    Ok(FrameStream::new(bytes)?)
}

struct StreamState<'a> {
    stream: Option<FrameStream<'a>>,
}

self_cell::self_cell!(
    struct PictureStream {
        owner: Box<[u8]>,
        // No covariance assumption about engine decoder internals. All stream
        // access/replacement happens inside a lifetime-bound closure.
        #[not_covariant]
        dependent: StreamState,
    }
);

/// Explicit admission plan (allocation-free for PNG). Pixel retention is independent
/// of frame count; callers add raw VFS snapshots and returned frame clones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PicturePlan {
    input: picture_input::Plan,
    header: PictureHeader,
    pub canvas_bytes: usize,
    pub retained_bytes: usize,
    pub temporary_bytes: usize,
    #[cfg(test)]
    pub codec_bytes: usize,
}

impl PicturePlan {
    pub fn header(&self) -> PictureHeader {
        self.header
    }

    pub fn read(bytes: &[u8], limits: PreviewLimits, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        check(cancelled)?;
        check_input(bytes, limits)?;
        let input = picture_input::Plan::read(bytes, cancelled)?;
        // For PNG/APNG never call read_info on untrusted compressed metadata.
        // WebP has no PNG metadata inflation and uses the engine header reader.
        let header = match input.fixed_header {
            Some(header) => header,
            None => PictureHeader::read(bytes)?,
        };
        let canvas_bytes = canvas_bytes([header.width, header.height], limits)?;
        let count =
            usize::try_from(header.frames).context(tr!(preview.image_frame_count_overflow))?;
        ensure!(
            count > 0 && count <= limits.max_frames,
            tr!(
                preview.image_frame_count_count_exceeds_limit,
                count = count,
                limit = limits.max_frames
            )
        );
        // PNG 0.18.1's unfilter buffer retains rows and 32 KiB history;
        // it doubles Vec capacity and may reallocate with old/new storage live.
        // Budget these (and two scratch rows) using the worst RGBA16 row, not
        // the normalized RGBA8 canvas. Fixed overhead covers its initial 128 KiB
        // buffer, inflater, small palette/control allocations and alignment.
        // Four sanitized inputs cover chunk buffer capacity/clones/reallocation.
        // See the stream audit for the pinned-code derivation and measurements.
        let png = input.fixed_header.is_some();
        let codec_bytes = if png {
            usize::try_from(header.width)?
                .checked_mul(8)
                .and_then(|n| n.checked_add(1))
                .and_then(|row| row.checked_mul(32))
                .and_then(|n| n.checked_add(1 << 20))
                .and_then(|n| {
                    input
                        .sanitized_len
                        .checked_mul(4)
                        .and_then(|source| n.checked_add(source))
                })
                .context(tr!(preview.png_decoder_workspace_size_overflow))?
        } else {
            0
        };
        // APNG Previous uses row-wise Vec growth: reserve 2C capacity rather
        // than C logical bytes, plus another C for its reallocating old buffer.
        // Non-PNG retains the existing WebP accounting; this is not a bound on
        // libwebp's private allocator or its ANMF descriptor/temporary storage.
        let temporary_bytes = if png { canvas_bytes } else { 0 };
        let retained_bytes = canvas_bytes
            .checked_mul(if png { 5 } else { 4 })
            .and_then(|n| n.checked_add(input.sanitized_len))
            .and_then(|n| n.checked_add(codec_bytes))
            .context(tr!(preview.image_canvas_memory_budget_overflow))?;
        ensure!(
            retained_bytes
                .checked_add(temporary_bytes)
                .is_some_and(|n| n <= limits.max_cached_bytes),
            tr!(preview.image_canvas_decoder_workspace_exceed_cache)
        );
        vera20k_core::assets::picture_file::check_picture_storage(
            u64::try_from(canvas_bytes)?.saturating_mul(3),
        )?;
        check(cancelled)?;
        Ok(Self {
            input,
            header,
            canvas_bytes,
            retained_bytes,
            temporary_bytes,
            #[cfg(test)]
            codec_bytes,
        })
    }
}

pub(crate) struct PictureDecoder {
    plan: PicturePlan,
    stream: PictureStream,
    size: [u32; 2],
    count: usize,
    canvas_bytes: usize,
    /// Admitted source, codec workspace and engine canvas capacity (not sampled heap use).
    working_bytes: usize,
    limits: PreviewLimits,
    next: usize,
    failed: bool,
    current: Option<RasterFrame>,
    embedded_palette: bool,
}

impl PictureDecoder {
    pub fn plan(&self) -> PicturePlan {
        self.plan
    }

    /// Upper bound for this decoder after caching a frame, without creating a
    /// FrameStream or allocating pixel canvases. Sum estimates for main/mask
    /// with checked arithmetic BEFORE constructing either compositor.
    #[cfg(test)]
    pub fn estimate_retained_bytes(bytes: &[u8], limits: PreviewLimits) -> Result<usize> {
        Ok(PicturePlan::read(bytes, limits, &|| false)?.retained_bytes)
    }

    #[cfg(test)]
    pub fn new(bytes: Vec<u8>, limits: PreviewLimits) -> Result<Self> {
        let plan = PicturePlan::read(&bytes, limits, &|| false)?;
        // The owned API can reuse a clean source allocation. If sanitization
        // needs a copy, bound that temporary peak and drop raw input BEFORE
        // constructing the engine (production borrows the retained VFS source).
        let clean = picture_input::sanitize(
            &bytes,
            limits.max_cached_bytes.saturating_sub(bytes.len()),
            &|| false,
        )?;
        let owned = match clean {
            std::borrow::Cow::Borrowed(_) => bytes.into_boxed_slice(),
            std::borrow::Cow::Owned(clean) => {
                drop(bytes);
                clean.into_boxed_slice()
            }
        };
        Self::from_sanitized(owned, plan, limits)
    }

    pub fn from_plan(
        bytes: &[u8],
        plan: PicturePlan,
        limits: PreviewLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        ensure!(
            plan.input == picture_input::Plan::read(bytes, cancelled)?,
            tr!(preview.image_changed_after_preflight)
        );
        let owned = plan.input.copy(bytes, cancelled)?;
        check(cancelled)?;
        Self::from_sanitized(owned, plan, limits)
    }

    fn from_sanitized(bytes: Box<[u8]>, plan: PicturePlan, limits: PreviewLimits) -> Result<Self> {
        let size = [plan.header.width, plan.header.height];
        let count =
            usize::try_from(plan.header.frames).context(tr!(preview.image_frame_count_overflow))?;
        let canvas_bytes = plan.canvas_bytes;
        let working_bytes = plan.retained_bytes - canvas_bytes;
        let embedded_palette = bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(25) == Some(&3);
        let stream = PictureStream::try_new(bytes, |bytes| {
            new_engine_stream(bytes).map(|stream| StreamState {
                stream: Some(stream),
            })
        })?;
        stream.with_dependent(|_, state| -> Result<()> {
            let stream = state
                .stream
                .as_ref()
                .context(tr!(preview.image_stream_unavailable))?;
            ensure!(
                stream.size() == size && stream.frame_count() == count,
                tr!(preview.image_stream_does_not_match_header)
            );
            Ok(())
        })?;
        Ok(Self {
            plan,
            stream,
            size,
            count,
            canvas_bytes,
            working_bytes,
            limits,
            next: 0,
            failed: false,
            current: None,
            embedded_palette,
        })
    }

    /// Conservative admitted storage, not an allocator measurement. Includes
    /// source, codec workspace, engine canvas/backup capacity and current cache.
    /// Pixel cache size is independent of animation length. Returned clones and
    /// the separate reallocating-backup peak are budgeted by the caller.
    /// Upper bound including the current-frame cache even before first decode.
    pub fn maximum_retained_bytes(&self) -> usize {
        self.working_bytes + self.canvas_bytes
    }

    pub fn retained_bytes(&self) -> usize {
        self.working_bytes + self.current.as_ref().map_or(0, |_| self.canvas_bytes)
    }

    pub fn frame(&mut self, index: usize, cancelled: &dyn Fn() -> bool) -> Result<RasterFrame> {
        check(cancelled)?;
        ensure!(
            index < self.count,
            tr!(
                preview.image_frame_index_out_range_count,
                index = index,
                count = self.count
            )
        );
        if let Some(current) = &self.current
            && current.index == index
        {
            return Ok(current.clone());
        }
        // A decode error exhausts the engine stream. Do not silently restart
        // on forward requests: a backward seek is the recovery boundary.
        if index < self.next {
            self.restart()?;
        } else if self.failed {
            bail!(tr!(preview.cannot_decode_image_stream_return_earlier));
        }
        ensure!(
            self.working_bytes
                .checked_add(self.canvas_bytes)
                .is_some_and(|value| value <= self.limits.max_cached_bytes),
            tr!(preview.current_image_frame_exceeds_cache_limit)
        );
        // Only the requested frame is cloned out of the reused engine canvas;
        // all skipped frames are composed in-place and immediately discarded.
        self.current = None;
        while self.next <= index {
            check(cancelled)?;
            let requested = self.next == index;
            let decoded = self.stream.with_dependent_mut(|_, state| -> Result<_> {
                let stream = state
                    .stream
                    .as_mut()
                    .context(tr!(preview.image_stream_unavailable))?;
                let rgba = stream
                    .next_frame()
                    .context(tr!(preview.image_stream_ended_early))??;
                ensure!(
                    rgba.len() == self.canvas_bytes,
                    tr!(preview.decoded_image_dimensions_do_not_match)
                );
                let rgba = requested.then(|| rgba.to_vec());
                let delay_ms = stream.delay_ms();
                Ok((rgba, delay_ms))
            });
            let (rgba, delay_ms) = match decoded {
                Ok(frame) => frame,
                Err(error) => {
                    self.failed = true;
                    return Err(error);
                }
            };
            self.next += 1;
            if let Some(rgba) = rgba {
                self.current = Some(RasterFrame {
                    size: self.size,
                    rgba,
                    indices: Vec::new(),
                    count: self.count,
                    index,
                    delay_ms,
                    embedded_palette: self.embedded_palette,
                });
            }
            // Keep the actual stream position if cancellation arrives after
            // decoding a frame, so a subsequent request can resume safely.
            check(cancelled)?;
        }
        self.current
            .as_ref()
            .cloned()
            .context(tr!(preview.current_image_frame_unavailable))
    }

    fn restart(&mut self) -> Result<()> {
        self.current = None;
        // Free old working canvases BEFORE allocating their replacement.
        // `replace` would temporarily retain two complete compositors, so
        // reset first drops the optional dependent.
        self.failed = true;
        self.stream
            .with_dependent_mut(|bytes, state| -> Result<()> {
                state.stream = None;
                state.stream = Some(new_engine_stream(bytes)?);
                Ok(())
            })?;
        self.next = 0;
        self.failed = false;
        Ok(())
    }
}

fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), tr!(preview.preview_canceled));
    Ok(())
}

fn check_input(bytes: &[u8], limits: PreviewLimits) -> Result<()> {
    let cap = limits.max_file_bytes.min(INPUT_BYTES_MAX);
    ensure!(
        bytes.len() <= cap,
        tr!(
            preview.image_size_size_bytes_exceeds_limit,
            size = bytes.len(),
            cap = cap
        )
    );
    Ok(())
}

fn canvas_bytes(size: [u32; 2], limits: PreviewLimits) -> Result<usize> {
    ensure!(
        size[0] > 0 && size[1] > 0,
        tr!(preview.image_canvas_dimensions_positive)
    );
    ensure!(
        size[0] <= limits.max_dimension && size[1] <= limits.max_dimension,
        tr!(
            preview.image_size_width_height_exceeds_maximum,
            width = size[0],
            height = size[1],
            limit = limits.max_dimension
        )
    );
    let pixels = u64::from(size[0]) * u64::from(size[1]);
    ensure!(
        pixels <= limits.max_pixels as u64,
        tr!(
            preview.image_pixel_count_pixels_exceeds_limit,
            pixels = pixels,
            limit = limits.max_pixels
        )
    );
    usize::try_from(pixels)
        .ok()
        .and_then(|value| value.checked_mul(4))
        .context(tr!(preview.image_canvas_byte_count_overflow))
}

#[cfg(test)]
#[path = "picture_tests.rs"]
pub(crate) mod tests;
