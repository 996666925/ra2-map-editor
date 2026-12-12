//! Shared PNG input isolation for bounded Picture readers and raw preview streams.
//!
//! The engine's PNG header reader also inflates iCCP, before pixel admission.
//! Pass only the PNG chunks used by its raw RGBA/APNG decoder to BOTH engine
//! entry points. Never inflate metadata here. WebP stays borrowed and unchanged.
use anyhow::{Context, Result, ensure};
use std::borrow::Cow;
use vera20k_core::assets::picture_file::PictureHeader;

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[cfg(test)]
thread_local! {
    pub(crate) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[expect(
    clippy::ptr_arg,
    reason = "budget the ownership variant, not just the byte slice"
)]
pub(crate) fn owned_bytes(bytes: &Cow<'_, [u8]>) -> usize {
    match bytes {
        Cow::Borrowed(_) => 0,
        Cow::Owned(bytes) => bytes.len(),
    }
}

/// Allocation-free input admission. Raw streams use `source_len` and
/// `sanitized_len` separately: VFS keeps the original, but the stream must own
/// only the sanitized input. Building readers can borrow metadata-free input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub source_len: usize,
    pub sanitized_len: usize,
    pub fixed_header: Option<PictureHeader>,
    needs_copy: bool,
}

impl Plan {
    pub fn read(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Self> {
        #[cfg(test)]
        SCANS.with(|scans| scans.set(scans.get() + 1));
        check_picture_cancelled(cancelled)?;
        if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            return Ok(Self {
                source_len: bytes.len(),
                sanitized_len: bytes.len(),
                fixed_header: None,
                needs_copy: false,
            });
        }
        ensure!(
            bytes.starts_with(SIGNATURE),
            "Invalid Picture PNG signature"
        );
        let mut sanitized_len = SIGNATURE.len();
        let mut needs_copy = false;
        walk(bytes, cancelled, |chunk, keep| {
            if keep {
                sanitized_len = picture_budget_add(sanitized_len, chunk.len())?;
            } else {
                needs_copy = true;
            }
            Ok(())
        })?;
        Ok(Self {
            source_len: bytes.len(),
            sanitized_len,
            fixed_header: header(bytes, cancelled)?,
            needs_copy,
        })
    }

    /// Allocate exactly the admitted sanitized source, not a raw clone followed
    /// by a second copy. The caller must have admitted the complete main/mask
    /// working set before invoking this for either stream.
    pub fn copy(&self, bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Box<[u8]>> {
        check_picture_cancelled(cancelled)?;
        ensure!(
            bytes.len() == self.source_len,
            "Picture source changed after admission"
        );
        let mut out = Vec::new();
        out.try_reserve_exact(self.sanitized_len)
            .context("Cannot allocate bounded Picture input")?;
        if self.needs_copy {
            out.extend_from_slice(SIGNATURE);
            walk(bytes, cancelled, |chunk, keep| {
                if keep {
                    ensure!(
                        out.len()
                            .checked_add(chunk.len())
                            .is_some_and(|n| n <= self.sanitized_len),
                        "Picture input changed after admission"
                    );
                    out.extend_from_slice(chunk);
                }
                Ok(())
            })?;
        } else {
            for block in bytes.chunks(64 << 10) {
                check_picture_cancelled(cancelled)?;
                out.extend_from_slice(block);
            }
        }
        ensure!(
            out.len() == self.sanitized_len,
            "Picture input changed after admission"
        );
        check_picture_cancelled(cancelled)?;
        Ok(out.into_boxed_slice())
    }
}

/// A metadata-free input is borrowed. Otherwise scan before allocating an
/// exactly-sized, bounded copy. Chunk payloads, ordering and CRCs are preserved
/// verbatim, including PLTE/tRNS and all APNG control/disposal/blend information.
pub(crate) fn sanitize<'a>(
    bytes: &'a [u8],
    max_copy: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Cow<'a, [u8]>> {
    let plan = Plan::read(bytes, cancelled)?;
    if !plan.needs_copy {
        return Ok(Cow::Borrowed(bytes));
    }
    ensure!(
        plan.sanitized_len <= max_copy,
        "Picture decoded budget exceeded by PNG sanitization"
    );
    Ok(Cow::Owned(plan.copy(bytes, cancelled)?.into_vec()))
}

fn check_picture_cancelled(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), "operation cancelled");
    Ok(())
}

fn picture_budget_add(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b)
        .context("Picture input budget arithmetic overflow")
}

/// Read fixed fields only, without constructing a PNG decoder. The caller has
/// already run `sanitize`, so chunk bounds and CRCs were checked. This protects
/// even the engine's read_info from huge IHDR/acTL allocation requests.
/// WebP has no PNG metadata path and keeps the engine's own header reader.
pub(crate) fn header(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Option<PictureHeader>> {
    check_picture_cancelled(cancelled)?;
    if !bytes.starts_with(SIGNATURE) {
        return Ok(None);
    }
    ensure!(
        bytes.get(8..12) == Some(13u32.to_be_bytes().as_slice())
            && bytes.get(12..16) == Some(b"IHDR"),
        "Invalid PNG IHDR"
    );
    let word = |at: usize| -> Result<u32> {
        Ok(u32::from_be_bytes(
            bytes
                .get(at..at + 4)
                .context("Truncated PNG header word")?
                .try_into()
                .unwrap(),
        ))
    };
    let mut header = PictureHeader {
        width: word(16)?,
        height: word(20)?,
        frames: 1,
    };
    let mut at = SIGNATURE.len();
    let mut animation = false;
    while at < bytes.len() {
        check_picture_cancelled(cancelled)?;
        let len = usize::try_from(word(at)?)?;
        let kind = bytes
            .get(at + 4..at + 8)
            .context("Truncated PNG chunk type")?;
        if kind == b"acTL" {
            ensure!(!animation && len == 8, "Invalid PNG animation control");
            header.frames = word(at + 8)?;
            animation = true;
        }
        at = at
            .checked_add(len)
            .and_then(|n| n.checked_add(12))
            .context("PNG header offset overflow")?;
        ensure!(at <= bytes.len(), "Truncated PNG header chunk");
    }
    Ok(Some(header))
}

fn walk(
    bytes: &[u8],
    cancelled: &dyn Fn() -> bool,
    mut visit: impl FnMut(&[u8], bool) -> Result<()>,
) -> Result<()> {
    let mut at = SIGNATURE.len();
    let mut ended = false;
    while at < bytes.len() {
        check_picture_cancelled(cancelled)?;
        let header_end = at.checked_add(8).context("PNG chunk offset overflow")?;
        let header = bytes
            .get(at..header_end)
            .context("Truncated PNG chunk header")?;
        let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        ensure!(len <= i32::MAX as usize, "Invalid PNG chunk length");
        let end = header_end
            .checked_add(len)
            .and_then(|n| n.checked_add(4))
            .context("PNG chunk length overflow")?;
        let chunk = bytes.get(at..end).context("Truncated PNG chunk payload")?;
        let kind: &[u8; 4] = header[4..8].try_into().unwrap();
        ensure!(
            kind.iter().all(u8::is_ascii_alphabetic) && kind[2].is_ascii_uppercase(),
            "Invalid PNG chunk type"
        );
        ensure!(
            at != SIGNATURE.len() || kind == b"IHDR",
            "PNG must start with IHDR"
        );
        let keep = matches!(
            kind,
            b"IHDR" | b"PLTE" | b"IDAT" | b"IEND" | b"tRNS" | b"acTL" | b"fcTL" | b"fdAT"
        );
        // Unknown critical chunks cannot safely be removed: they may change
        // pixel interpretation. Reject instead of silently inventing pixels.
        ensure!(
            keep || kind[0].is_ascii_lowercase(),
            "Unsupported critical PNG chunk"
        );
        let expected = u32::from_be_bytes(chunk[chunk.len() - 4..].try_into().unwrap());
        ensure!(
            crc32(&chunk[4..chunk.len() - 4], cancelled)? == expected,
            "PNG chunk CRC mismatch"
        );
        visit(chunk, keep)?;
        at = end;
        if kind == b"IEND" {
            ensure!(
                len == 0 && at == bytes.len(),
                "Invalid PNG end or trailing data"
            );
            ended = true;
            break;
        }
    }
    ensure!(ended, "PNG has no IEND chunk");
    Ok(())
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

fn crc32(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<u32> {
    let mut crc = !0u32;
    for block in bytes.chunks(64 << 10) {
        check_picture_cancelled(cancelled)?;
        for &byte in block {
            crc = (crc >> 8) ^ CRC_TABLE[((crc as u8) ^ byte) as usize];
        }
    }
    Ok(!crc)
}

#[cfg(test)]
#[path = "picture_test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
#[path = "picture_allocation_test_support.rs"]
pub(crate) mod allocation_tests;
