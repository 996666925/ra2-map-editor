//! Host-side contract for isolated Picture decoding. No OS dependency belongs in
//! assets; production hosts inject a bounded process factory. There is no native
//! WebP fallback when the host does not provide isolation.
use super::{
    PictureView,
    picture_worker::{Header, Limits},
};
use anyhow::{Context, Result, ensure};

/// Covers bounded JSON/envelopes, request metadata and error decoding. Pixel and
/// source storage are counted separately. This is not whole-process RSS.
pub const HOST_PROTOCOL_BYTES: usize = 64 << 10;

pub struct PictureSample {
    pub header: Header,
    pub index: usize,
    pub delay_ms: Option<u32>,
    pub embedded_palette: bool,
    pub rgba: Vec<u8>,
}

pub trait PictureSession: Send {
    fn header(&self) -> Header;
    fn sample(
        &mut self,
        index: usize,
        view: PictureView,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureSample>;
}

pub trait PictureSessionFactory: Send + Sync {
    fn open(
        &self,
        main: &[u8],
        mask: Option<&[u8]>,
        limits: Limits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Box<dyn PictureSession>>;
    /// Explicit per-child committed-memory limit, independent of the host cache.
    fn memory_limit_bytes(&self) -> usize;
}

/// Detect only the container signature. Never invoke the native WebP header
/// parser in the editor process, including for a .png-named WebP.
pub fn is_webp(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
}

pub fn open_host_bytes(source_bytes: usize, limits: Limits) -> Result<usize> {
    let limits = limits.validate()?;
    // On a failed frame request the UI may still show its last good image.
    // Reopening has not received the new header yet, so reserve the largest
    // previous RGBA admitted by these immutable service limits.
    let pixels = (u64::from(limits.max_dimension) * u64::from(limits.max_dimension))
        .min(limits.max_pixels as u64);
    let previous = usize::try_from(pixels)?
        .checked_mul(4)
        .context("Previous Picture size overflow")?;
    source_bytes
        .checked_mul(2)
        .and_then(|n| n.checked_add(previous))
        .and_then(|n| n.checked_add(HOST_PROTOCOL_BYTES))
        .context("Picture host Open budget overflow")
}

pub fn sample_host_bytes(source_bytes: usize, canvas_bytes: usize) -> Result<usize> {
    // One currently displayed RGBA may remain alive during frame playback,
    // besides the response packet and the newly decoded RGBA. GPU/egui texture
    // storage is a separate renderer budget, not this host-side cache limit.
    canvas_bytes
        .checked_mul(3)
        .and_then(|n| n.checked_add(source_bytes))
        .and_then(|n| n.checked_add(HOST_PROTOCOL_BYTES))
        .context("Picture host Sample budget overflow")
}

pub fn admit_open(source_bytes: usize, limits: Limits) -> Result<()> {
    ensure!(
        open_host_bytes(source_bytes, limits)? <= limits.max_cached_bytes,
        "Picture source and Open packet exceed host cache budget"
    );
    Ok(())
}

pub fn admit_sample(source_bytes: usize, header: Header, limits: Limits) -> Result<()> {
    let canvas = header.validate(limits)?;
    ensure!(
        sample_host_bytes(source_bytes, canvas)? <= limits.max_cached_bytes,
        "Picture source, response and RGBA exceed host cache budget"
    );
    Ok(())
}
