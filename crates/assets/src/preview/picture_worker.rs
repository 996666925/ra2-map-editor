//! Typed raw-Picture worker protocol. The host supplies exact VFS bytes, never
//! paths to resolve again. Run this entry point ONLY in a memory-limited child;
//! the logical canvas budget is not a bound on native libwebp allocations.
use super::{
    PictureView, PreviewLimits,
    backend::picture::{PictureDecoder, PicturePlan},
};
use crate::building_activity_worker::{Frame, read_frame, write_frame};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::Language;
use serde::{Deserialize, Serialize};
use std::{io, ops::Range};

pub const CLI_FLAG: &str = "--__picture-worker";
pub const VERSION: u32 = 1;
pub const MAX_REQUEST_BYTES: usize = (64 << 20) + (64 << 10);
pub const MAX_RESPONSE_BYTES: usize = (64 << 20) + (64 << 10);
pub const MAX_METADATA_BYTES: usize = 8 << 10;
pub const MAX_FILE_BYTES: usize = 32 << 20;
pub const MAX_RGBA_BYTES: usize = 64 << 20;
const MAX_ERROR_BYTES: usize = 2048;
// Encoded envelope plus the fixed-size stack buffer used while serializing it.
const RESPONSE_OVERHEAD_BYTES: usize = 4 + 2 * MAX_METADATA_BYTES;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_file_bytes: usize,
    pub max_cached_bytes: usize,
    pub max_pixels: usize,
    pub max_dimension: u32,
    pub max_frames: usize,
}
impl From<PreviewLimits> for Limits {
    fn from(value: PreviewLimits) -> Self {
        Self {
            max_file_bytes: value.max_file_bytes,
            max_cached_bytes: value.max_cached_bytes,
            max_pixels: value.max_pixels,
            max_dimension: value.max_dimension,
            max_frames: value.max_frames,
        }
    }
}
impl Limits {
    pub fn validate(self) -> Result<Self> {
        ensure!(
            (1..=MAX_FILE_BYTES).contains(&self.max_file_bytes),
            "Invalid Picture input limit"
        );
        ensure!(
            (1..=512 << 20).contains(&self.max_cached_bytes),
            "Invalid Picture logical memory limit"
        );
        ensure!(
            (1..=MAX_RGBA_BYTES / 4).contains(&self.max_pixels),
            "Invalid Picture pixel limit"
        );
        ensure!(
            (1..=65535).contains(&self.max_dimension),
            "Invalid Picture dimension limit"
        );
        ensure!(
            (1..=65_025).contains(&self.max_frames),
            "Invalid Picture frame limit"
        );
        Ok(self)
    }
    fn preview(self) -> PreviewLimits {
        PreviewLimits {
            max_file_bytes: self.max_file_bytes,
            max_cached_bytes: self.max_cached_bytes,
            max_pixels: self.max_pixels,
            max_dimension: self.max_dimension,
            max_frames: self.max_frames,
            ..PreviewLimits::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub size: [u32; 2],
    pub frames: usize,
}
impl Header {
    pub fn validate(self, limits: Limits) -> Result<usize> {
        let limits = limits.validate()?;
        ensure!(
            self.size
                .into_iter()
                .all(|v| v > 0 && v <= limits.max_dimension),
            "Invalid Picture output dimensions"
        );
        ensure!(
            self.frames > 0 && self.frames <= limits.max_frames,
            "Invalid Picture output frame count"
        );
        let pixels = u64::from(self.size[0]) * u64::from(self.size[1]);
        ensure!(
            pixels <= limits.max_pixels as u64,
            "Picture output pixel limit exceeded"
        );
        let bytes = usize::try_from(pixels)?
            .checked_mul(4)
            .context("Picture output overflow")?;
        ensure!(
            bytes <= MAX_RGBA_BYTES && bytes <= limits.max_cached_bytes,
            "Picture output byte limit exceeded"
        );
        Ok(bytes)
    }
    fn from_plan(plan: PicturePlan) -> Self {
        let h = plan.header();
        Self {
            size: [h.width, h.height],
            frames: h.frames as usize,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum RequestHeader {
    Open {
        version: u32,
        #[serde(default)]
        language: Language,
        token: u64,
        limits: Limits,
        main_len: usize,
        mask_len: usize,
    },
    Sample {
        version: u32,
        #[serde(default)]
        language: Language,
        token: u64,
        index: usize,
        channel: u8,
    },
}
impl RequestHeader {
    fn language(&self) -> Language {
        match *self {
            Self::Open { language, .. } | Self::Sample { language, .. } => language,
        }
    }
    fn token(&self) -> u64 {
        match *self {
            Self::Open { token, .. } | Self::Sample { token, .. } => token,
        }
    }
    fn version(&self) -> u32 {
        match *self {
            Self::Open { version, .. } | Self::Sample { version, .. } => version,
        }
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum ResponseHeader {
    Opened {
        version: u32,
        token: u64,
        header: Header,
    },
    Image {
        version: u32,
        token: u64,
        header: Header,
        index: usize,
        delay_ms: Option<u32>,
        embedded_palette: bool,
        rgba_len: usize,
    },
    Error {
        version: u32,
        token: u64,
        message: String,
    },
}

#[derive(Debug)]
pub enum Response {
    Opened {
        token: u64,
        header: Header,
    },
    Image {
        token: u64,
        header: Header,
        index: usize,
        delay_ms: Option<u32>,
        embedded_palette: bool,
        rgba: Vec<u8>,
    },
    Error {
        token: u64,
        message: String,
    },
}

fn pack(header: &impl Serialize, body: &[u8], cap: usize) -> Result<Vec<u8>> {
    pack_parts(header, &[body], cap)
}

fn pack_parts(header: &impl Serialize, parts: &[&[u8]], cap: usize) -> Result<Vec<u8>> {
    // Bounded stack serialization avoids even a temporary metadata Vec. Compute
    // the entire envelope length before the one and only packet allocation.
    let mut metadata = [0u8; MAX_METADATA_BYTES];
    let metadata_len = {
        let mut writer = io::Cursor::new(metadata.as_mut_slice());
        serde_json::to_writer(&mut writer, header).context("Picture metadata limit exceeded")?;
        writer.position() as usize
    };
    ensure!(metadata_len > 0, "Empty Picture metadata");
    let len = parts.iter().try_fold(4 + metadata_len, |n, part| {
        n.checked_add(part.len()).context("Picture packet overflow")
    })?;
    ensure!(len <= cap, "Picture packet limit exceeded");
    let mut out = Vec::new();
    out.try_reserve_exact(len)?;
    out.extend_from_slice(&(metadata_len as u32).to_le_bytes());
    out.extend_from_slice(&metadata[..metadata_len]);
    for part in parts {
        out.extend_from_slice(part);
    }
    Ok(out)
}
fn metadata<T: for<'de> Deserialize<'de>>(packet: &[u8], cap: usize) -> Result<(T, usize)> {
    ensure!(packet.len() <= cap, "Picture packet limit exceeded");
    let length = u32::from_le_bytes(
        packet
            .get(..4)
            .context("Truncated Picture metadata length")?
            .try_into()
            .unwrap(),
    ) as usize;
    ensure!(
        length > 0 && length <= MAX_METADATA_BYTES,
        "Invalid Picture metadata length"
    );
    let end = 4usize
        .checked_add(length)
        .context("Picture metadata overflow")?;
    let header = serde_json::from_slice(packet.get(4..end).context("Truncated Picture metadata")?)?;
    Ok((header, end))
}

/// Encode an Open with one heap allocation, after checking its complete length.
/// No intermediate metadata or source-pair Vec is allocated. The caller must
/// reserve both original VFS bytes and this packet.
pub fn encode_open(
    token: u64,
    limits: Limits,
    main: &[u8],
    mask: Option<&[u8]>,
) -> Result<Vec<u8>> {
    ensure!(token != 0, "Picture session token is zero");
    let limits = limits.validate()?;
    ensure!(
        !main.is_empty() && main.len() <= limits.max_file_bytes,
        "Invalid main Picture length"
    );
    let mask = mask.unwrap_or_default();
    ensure!(
        mask.len() <= limits.max_file_bytes,
        "Invalid mask Picture length"
    );
    let header = RequestHeader::Open {
        version: VERSION,
        language: ra2_map_i18n::selected_language(),
        token,
        limits,
        main_len: main.len(),
        mask_len: mask.len(),
    };
    pack_parts(&header, &[main, mask], MAX_REQUEST_BYTES)
}
pub fn encode_sample(token: u64, index: usize, view: PictureView) -> Result<Vec<u8>> {
    ensure!(token != 0, "Picture session token is zero");
    let channel = match view {
        PictureView::Color => 0,
        PictureView::MaskRed => 1,
        PictureView::MaskGreen => 2,
        PictureView::MaskBlue => 3,
        PictureView::MaskAlpha => 4,
    };
    pack(
        &RequestHeader::Sample {
            version: VERSION,
            language: ra2_map_i18n::selected_language(),
            token,
            index,
            channel,
        },
        &[],
        MAX_REQUEST_BYTES,
    )
}
/// Error token zero is reserved for requests without a decodable/nonzero token.
/// Successful responses always have a nonzero token. The caller must also match
/// the returned token/header/index against its own outstanding typed request.
pub fn decode_response(packet: &[u8], limits: Limits) -> Result<Response> {
    let limits = limits.validate()?;
    let (header, body): (ResponseHeader, usize) = metadata(packet, MAX_RESPONSE_BYTES)?;
    let bytes = &packet[body..];
    match header {
        ResponseHeader::Opened {
            version,
            token,
            header,
        } => {
            ensure!(
                version == VERSION && token != 0 && bytes.is_empty(),
                "Invalid Picture Opened response"
            );
            header.validate(limits)?;
            Ok(Response::Opened { token, header })
        }
        ResponseHeader::Image {
            version,
            token,
            header,
            index,
            delay_ms,
            embedded_palette,
            rgba_len,
        } => {
            ensure!(
                version == VERSION && token != 0,
                "Invalid Picture response identity"
            );
            ensure!(index < header.frames, "Invalid Picture output index");
            ensure!(
                header.validate(limits)? == rgba_len && bytes.len() == rgba_len,
                "Invalid Picture RGBA length"
            );
            Ok(Response::Image {
                token,
                header,
                index,
                delay_ms,
                embedded_palette,
                rgba: {
                    let mut rgba = Vec::new();
                    rgba.try_reserve_exact(bytes.len())
                        .context("Reserve Picture RGBA")?;
                    rgba.extend_from_slice(bytes);
                    rgba
                },
            })
        }
        ResponseHeader::Error {
            version,
            token,
            message,
        } => {
            ensure!(
                version == VERSION && bytes.is_empty() && message.len() <= MAX_ERROR_BYTES,
                "Invalid Picture error response"
            );
            Ok(Response::Error { token, message })
        }
    }
}
fn encode_response(response: Response) -> Result<Vec<u8>> {
    match response {
        Response::Opened { token, header } => pack(
            &ResponseHeader::Opened {
                version: VERSION,
                token,
                header,
            },
            &[],
            MAX_RESPONSE_BYTES,
        ),
        Response::Image {
            token,
            header,
            index,
            delay_ms,
            embedded_palette,
            rgba,
        } => pack(
            &ResponseHeader::Image {
                version: VERSION,
                token,
                header,
                index,
                delay_ms,
                embedded_palette,
                rgba_len: rgba.len(),
            },
            &rgba,
            MAX_RESPONSE_BYTES,
        ),
        Response::Error { token, mut message } => {
            // Leave ample space for the fixed Error fields, even with a full
            // u64 token. Control bytes may need six bytes of JSON escaping.
            let mut escaped = 0;
            let mut end = 0;
            for (at, ch) in message.char_indices() {
                let raw_end = at + ch.len_utf8();
                let encoded = match ch {
                    '"' | '\\' => 2,
                    '\u{0}'..='\u{1f}' => 6,
                    _ => ch.len_utf8(),
                };
                if raw_end > MAX_ERROR_BYTES || escaped + encoded > MAX_METADATA_BYTES - 128 {
                    break;
                }
                escaped += encoded;
                end = raw_end;
            }
            message.truncate(end);
            pack(
                &ResponseHeader::Error {
                    version: VERSION,
                    token,
                    message,
                },
                &[],
                MAX_RESPONSE_BYTES,
            )
        }
    }
}

struct Pair {
    token: u64,
    limits: Limits,
    header: Header,
    packet: Vec<u8>,
    main: Range<usize>,
    mask: Option<Range<usize>>,
    plans: [Option<PicturePlan>; 2],
    decoders: [Option<PictureDecoder>; 2],
}
impl Pair {
    fn open(
        token: u64,
        limits: Limits,
        packet: Vec<u8>,
        body: usize,
        main_len: usize,
        mask_len: usize,
    ) -> Result<Self> {
        let limits = limits.validate()?;
        ensure!(token != 0, "Picture session token is zero");
        ensure!(body <= packet.len(), "Truncated Picture source envelope");
        ensure!(
            packet.len() <= MAX_REQUEST_BYTES,
            "Picture packet limit exceeded"
        );
        ensure!(
            main_len > 0 && main_len <= limits.max_file_bytes && mask_len <= limits.max_file_bytes,
            "Invalid Picture source lengths"
        );
        let main_end = body
            .checked_add(main_len)
            .context("Picture source length overflow")?;
        let end = main_end
            .checked_add(mask_len)
            .context("Picture source length overflow")?;
        ensure!(
            packet.len() == end,
            "Truncated or trailing Picture source bytes"
        );
        let main = body..main_end;
        let mask = (mask_len != 0).then_some(main_end..end);
        let a = PicturePlan::read(&packet[main.clone()], limits.preview(), &|| false)?;
        let b = mask
            .clone()
            .map(|r| PicturePlan::read(&packet[r], limits.preview(), &|| false))
            .transpose()?;
        let header = Header::from_plan(a);
        header.validate(limits)?;
        if let Some(b) = b {
            ensure!(
                header == Header::from_plan(b),
                "Picture mask dimensions or frames differ"
            );
        }
        // Source envelope, both streams/caches/returned frames, reallocations,
        // and one encoded response. Native allocations additionally require the
        // parent's enforced process memory limit; never treat this as that limit.
        let peak = [Some(a), b]
            .into_iter()
            .flatten()
            .try_fold(packet.capacity(), |n, p| {
                n.checked_add(p.retained_bytes)
                    .and_then(|n| n.checked_add(p.canvas_bytes))
                    .and_then(|n| n.checked_add(p.temporary_bytes))
                    .context("Picture pair budget overflow")
            })?;
        let peak = peak
            .checked_add(a.canvas_bytes)
            .and_then(|n| n.checked_add(RESPONSE_OVERHEAD_BYTES))
            .context("Picture response budget overflow")?;
        ensure!(
            peak <= limits.max_cached_bytes,
            "Picture pair logical budget exceeded"
        );
        Ok(Self {
            token,
            limits,
            header,
            // Retain the admitted allocation: shrinking to Box could allocate
            // another complete source envelope before freeing the original.
            packet,
            main,
            mask,
            plans: [Some(a), b],
            decoders: [None, None],
        })
    }
    fn sample(&mut self, index: usize, channel: u8) -> Result<Response> {
        ensure!(
            index < self.header.frames && channel <= 4,
            "Invalid Picture frame or channel"
        );
        ensure!(
            channel == 0 || self.mask.is_some(),
            "Picture mask is missing"
        );
        for member in 0..if channel == 0 { 1 } else { 2 } {
            if self.decoders[member].is_none() {
                let range = if member == 0 {
                    self.main.clone()
                } else {
                    self.mask.clone().context("Missing Picture mask")?
                };
                let plan = self.plans[member].context("Missing Picture plan")?;
                self.decoders[member] = Some(PictureDecoder::from_plan(
                    &self.packet[range],
                    plan,
                    self.limits.preview(),
                    &|| false,
                )?);
            }
        }
        let rgba_bytes = self.header.validate(self.limits)?;
        let mut frame = self.decoders[0]
            .as_mut()
            .context("Missing Picture decoder")?
            .frame(index, &|| false)?;
        ensure!(
            frame.size == self.header.size
                && frame.count == self.header.frames
                && frame.index == index
                && frame.rgba.len() == rgba_bytes,
            "Picture decoder changed its header or RGBA length"
        );
        if channel != 0 {
            let mask = self.decoders[1]
                .as_mut()
                .context("Missing Picture mask decoder")?
                .frame(index, &|| false)?;
            ensure!(
                mask.size == self.header.size
                    && mask.count == self.header.frames
                    && mask.index == index
                    && mask.rgba.len() == rgba_bytes,
                "Picture mask changed its header or RGBA length"
            );
            for (target, source) in frame
                .rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(mask.rgba.as_chunks::<4>().0)
            {
                let value = source[usize::from(channel - 1)];
                *target = [value, value, value, 255];
            }
        }
        Ok(Response::Image {
            token: self.token,
            header: self.header,
            index,
            delay_ms: frame.delay_ms,
            embedded_palette: frame.embedded_palette,
            rgba: frame.rgba,
        })
    }
}
#[derive(Default)]
struct Worker {
    pair: Option<Pair>,
}
impl Worker {
    fn handle(&mut self, packet: Vec<u8>) -> Result<Vec<u8>> {
        let parsed = metadata::<RequestHeader>(&packet, MAX_REQUEST_BYTES);
        let (token, language) = parsed
            .as_ref()
            .map_or((0, Language::default()), |(h, _)| (h.token(), h.language()));
        let _language = ra2_map_i18n::enter(language);
        let result = (|| {
            let (request, body) = parsed?;
            ensure!(
                request.version() == VERSION,
                "Unsupported Picture request version"
            );
            ensure!(token != 0, "Picture session token is zero");
            match request {
                RequestHeader::Open {
                    limits,
                    main_len,
                    mask_len,
                    ..
                } => {
                    self.pair = None;
                    let pair = Pair::open(token, limits, packet, body, main_len, mask_len)?;
                    let header = pair.header;
                    self.pair = Some(pair);
                    Ok(Response::Opened { token, header })
                }
                RequestHeader::Sample { index, channel, .. } => {
                    ensure!(body == packet.len(), "Trailing Picture Sample bytes");
                    drop(packet);
                    let pair = self.pair.as_mut().context("Picture session is not open")?;
                    ensure!(pair.token == token, "Picture session token mismatch");
                    pair.sample(index, channel)
                }
            }
        })();
        // Encoding failure is a session failure too, not an opportunity to
        // keep sampling a partially advanced decoder.
        match result.and_then(encode_response) {
            Ok(response) => Ok(response),
            Err(error) => {
                self.pair = None;
                encode_response(Response::Error {
                    token,
                    message: format!("{error:#}"),
                })
            }
        }
    }
}

/// Blocking stdio loop for the trusted, memory-limited Picture child. The host
/// must kill the process on cancellation/timeout; native decode is not cooperative.
pub fn run_stdio() -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    run(&mut input, &mut output)
}

fn run(input: &mut impl io::BufRead, output: &mut impl io::Write) -> Result<()> {
    let mut worker = Worker::default();
    loop {
        // Only EOF between frames is clean. read_frame must report truncated
        // length, sequence and payload as protocol errors.
        if input.fill_buf()?.is_empty() {
            return Ok(());
        }
        let frame = read_frame(input, MAX_REQUEST_BYTES)?;
        let response = worker.handle(frame.payload)?;
        write_frame(
            output,
            &Frame {
                sequence: frame.sequence,
                payload: response,
            },
            MAX_RESPONSE_BYTES,
        )?;
    }
}

/// In-process protocol adapter for tests; never a production isolation fallback.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestWorker(Worker);
#[cfg(test)]
impl TestWorker {
    pub(crate) fn exchange(&mut self, packet: Vec<u8>) -> Result<Vec<u8>> {
        self.0.handle(packet)
    }
}

#[cfg(test)]
#[path = "picture_worker_tests.rs"]
mod tests;
