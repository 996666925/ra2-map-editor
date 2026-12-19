//! Private-child protocol for actual native building activity sampling.
//!
//! Framing, decoded image bytes and messages are bounded here. Native Rules,
//! resource binding, archive IO and allocation are NOT fully bounded in process:
//! the caller must launch this child under an enforced memory Job and timeout.
//! Nothing opens an installation until a validated Open request is received.
//! Stdout is exclusively the protocol; diagnostics belong to stderr.
use crate::{
    assets::{AssetInfo, DecodedImage, Install},
    building_activity::{BuildingActivitySample, BuildingActivitySession},
    building_animation_clock::{
        BuildingAnimationSample, MAX_BUILDING_ANIMATION_SLOTS, MAX_BUILDING_ANIMATION_TICKS,
    },
    map_resources::MapResources,
    preview::PreviewSource,
};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::Language;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    path::PathBuf,
    sync::Arc,
};
use vera20k_core::rules::ini_parser::IniFile;

pub const CLI_FLAG: &str = "--__building-activity-worker";
pub const PROTOCOL_VERSION: u32 = 2;
pub const MAX_MAP_BYTES: usize = ra2_map_document::source::MAX_SOURCE_BYTES;
pub const MAX_REQUEST_METADATA_BYTES: usize = 8 << 20;
pub const MAX_REQUEST_BYTES: usize = 4 + MAX_REQUEST_METADATA_BYTES + MAX_MAP_BYTES;
pub const MAX_RESPONSE_BYTES: usize = 40 << 20;
pub const MAX_IMAGE_BYTES: usize = 32 << 20;
const MAX_METADATA_BYTES: usize = 1 << 20;
const MAX_ERROR_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub sequence: u64,
    pub payload: Vec<u8>,
}

/// Wire: u32 payload length LE, u64 nonzero sequence LE, raw payload.
/// The caller-supplied limit is checked before reserving payload memory.
pub fn read_frame(reader: &mut impl Read, max_bytes: usize) -> Result<Frame> {
    let mut length = [0; 4];
    reader
        .read_exact(&mut length)
        .context("Read worker frame length")?;
    let length = u32::from_le_bytes(length) as usize;
    ensure!(
        length != 0 && length <= max_bytes,
        "Invalid worker frame length {length}"
    );
    let mut sequence = [0; 8];
    reader
        .read_exact(&mut sequence)
        .context("Read worker frame sequence")?;
    let sequence = u64::from_le_bytes(sequence);
    ensure!(sequence != 0, "Worker sequence must be nonzero");
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(length)
        .context("Reserve worker frame")?;
    payload.resize(length, 0);
    reader
        .read_exact(&mut payload)
        .context("Read worker frame payload")?;
    Ok(Frame { sequence, payload })
}

pub fn write_frame(writer: &mut impl Write, frame: &Frame, max_bytes: usize) -> Result<()> {
    ensure!(frame.sequence != 0, "Worker sequence must be nonzero");
    ensure!(
        !frame.payload.is_empty() && frame.payload.len() <= max_bytes,
        "Invalid worker frame length"
    );
    let length = u32::try_from(frame.payload.len()).context("Worker frame exceeds u32")?;
    writer.write_all(&length.to_le_bytes())?;
    writer.write_all(&frame.sequence.to_le_bytes())?;
    writer.write_all(&frame.payload)?;
    writer.flush().context("Flush worker frame")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerSource {
    pub directory: PathBuf,
    pub resources: Option<MapResources>,
    pub theater: String,
    pub bundled_ice: bool,
    /// Mandatory exact production ResourceView identity; never an empty bypass.
    pub revision: String,
}

impl From<&PreviewSource> for WorkerSource {
    fn from(source: &PreviewSource) -> Self {
        Self {
            directory: source.directory.clone(),
            resources: source.resources.clone(),
            theater: source.theater.clone(),
            bundled_ice: source.bundled_ice,
            revision: source.revision.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum WorkerRequest {
    Open {
        source: Box<WorkerSource>,
        map: Vec<u8>,
        multiplayer: bool,
        mode: Option<String>,
        extra_art: Option<String>,
        id: String,
    },
    /// Matches BuildingActivitySession::sample's actual signed health input.
    Sample {
        authored_health: i32,
        house_blackout: bool,
        tick: u32,
    },
    Close,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerSlot {
    pub native_slot: u8,
    pub sample: BuildingAnimationSample,
}

#[derive(Clone)]
pub struct WorkerSample {
    pub tick: u32,
    pub body_frame: i32,
    pub damaged: bool,
    pub slots: Vec<WorkerSlot>,
    pub body: DecodedImage,
    pub shadow: Option<DecodedImage>,
}

#[derive(Clone)]
pub enum WorkerResponse {
    Opened {
        protocol_version: u32,
        id: String,
        revision: String,
    },
    Sample(Box<WorkerSample>),
    Closed,
    Error {
        message: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestEnvelope {
    version: u32,
    #[serde(default)]
    language: Language,
    request: RequestMetadata,
}

// Only this bounded header is JSON. Raw map bytes never enter serde.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RequestMetadata {
    Open {
        source: Box<WorkerSource>,
        map_bytes: u32,
        multiplayer: bool,
        mode: Option<String>,
        extra_art: Option<String>,
        id: String,
    },
    Sample {
        authored_health: i32,
        house_blackout: bool,
        tick: u32,
    },
    Close,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RequestMetadataRef<'a> {
    Open {
        source: &'a WorkerSource,
        map_bytes: u32,
        multiplayer: bool,
        mode: Option<&'a str>,
        extra_art: Option<&'a str>,
        id: &'a str,
    },
    Sample {
        authored_health: i32,
        house_blackout: bool,
        tick: u32,
    },
    Close,
}

struct LimitedBytes {
    bytes: Vec<u8>,
    maximum: usize,
}
impl Write for LimitedBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.maximum.saturating_sub(self.bytes.len()) {
            return Err(io::Error::other("Worker metadata exceeds limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn json_bytes(value: &impl Serialize, maximum: usize) -> Result<Vec<u8>> {
    let mut out = LimitedBytes {
        bytes: Vec::new(),
        maximum,
    };
    serde_json::to_writer(&mut out, value).context("Encode worker metadata")?;
    Ok(out.bytes)
}
fn validate_request(request: &WorkerRequest) -> Result<()> {
    match request {
        WorkerRequest::Open {
            source, id, map, ..
        } => {
            ensure!(
                map.len() <= MAX_MAP_BYTES,
                "Worker map exceeds source byte limit"
            );
            ensure!(
                !source.revision.trim().is_empty() && source.revision.len() <= 1024,
                "Worker requires a resource revision"
            );
            ensure!(!id.is_empty() && id.len() <= 256, "Invalid building ID");
            ensure!(
                !source.theater.is_empty() && source.theater.len() <= 128,
                "Invalid source theater"
            );
            ensure!(
                !source.bundled_ice || source.theater.eq_ignore_ascii_case("SNOW"),
                "Bundled ice requires SNOW"
            );
        }
        WorkerRequest::Sample { tick, .. } => ensure!(
            *tick <= MAX_BUILDING_ANIMATION_TICKS,
            "Worker tick budget exceeded"
        ),
        WorkerRequest::Close => {}
    }
    Ok(())
}
/// Request payload: u32 metadata length LE, versioned JSON metadata, then
/// exactly Open.map_bytes raw bytes. Sample and Close have no binary tail.
pub fn encode_request(request: &WorkerRequest) -> Result<Vec<u8>> {
    validate_request(request)?;
    // All large fields are borrowed; in particular the map is copied only once,
    // into the final wire buffer, never into metadata or a cloned request.
    #[derive(Serialize)]
    struct Envelope<'a> {
        version: u32,
        language: Language,
        request: RequestMetadataRef<'a>,
    }
    let (header, map) = match request {
        WorkerRequest::Open {
            source,
            map,
            multiplayer,
            mode,
            extra_art,
            id,
        } => (
            RequestMetadataRef::Open {
                source,
                map_bytes: u32::try_from(map.len()).context("Map length exceeds u32")?,
                multiplayer: *multiplayer,
                mode: mode.as_deref(),
                extra_art: extra_art.as_deref(),
                id,
            },
            map.as_slice(),
        ),
        WorkerRequest::Sample {
            authored_health,
            house_blackout,
            tick,
        } => (
            RequestMetadataRef::Sample {
                authored_health: *authored_health,
                house_blackout: *house_blackout,
                tick: *tick,
            },
            &[][..],
        ),
        WorkerRequest::Close => (RequestMetadataRef::Close, &[][..]),
    };
    let json = json_bytes(
        &Envelope {
            version: PROTOCOL_VERSION,
            language: ra2_map_i18n::selected_language(),
            request: header,
        },
        MAX_REQUEST_METADATA_BYTES,
    )?;
    let total = 4usize
        .checked_add(json.len())
        .and_then(|n| n.checked_add(map.len()))
        .context("Request size overflow")?;
    ensure!(total <= MAX_REQUEST_BYTES, "Request exceeds wire budget");
    let mut out = Vec::new();
    out.try_reserve_exact(total)
        .context("Reserve encoded request")?;
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(map);
    Ok(out)
}
pub fn decode_request(payload: &[u8]) -> Result<WorkerRequest> {
    decode_localized_request(payload).map(|(_, request)| request)
}
fn decode_localized_request(payload: &[u8]) -> Result<(Language, WorkerRequest)> {
    ensure!(
        payload.len() >= 4 && payload.len() <= MAX_REQUEST_BYTES,
        "Invalid request size"
    );
    let mut bytes = payload;
    let length =
        u32::from_le_bytes(take(&mut bytes, 4)?.try_into().expect("four-byte length")) as usize;
    ensure!(
        length != 0 && length <= MAX_REQUEST_METADATA_BYTES,
        "Invalid request metadata length"
    );
    // Metadata allocation is limited independently; the map tail is not copied
    // until its declared length, limits and every request field are validated.
    let envelope: RequestEnvelope = serde_json::from_slice(take(&mut bytes, length)?)
        .context("Decode worker request metadata")?;
    ensure!(
        envelope.version == PROTOCOL_VERSION,
        "Unsupported worker protocol version"
    );
    let mut request = match envelope.request {
        RequestMetadata::Open {
            source,
            map_bytes,
            multiplayer,
            mode,
            extra_art,
            id,
        } => {
            let length = map_bytes as usize;
            ensure!(
                length <= MAX_MAP_BYTES,
                "Worker map exceeds source byte limit"
            );
            ensure!(
                bytes.len() == length,
                "Invalid Open map byte count or trailing data"
            );
            WorkerRequest::Open {
                source,
                map: Vec::new(),
                multiplayer,
                mode,
                extra_art,
                id,
            }
        }
        RequestMetadata::Sample {
            authored_health,
            house_blackout,
            tick,
        } => {
            ensure!(bytes.is_empty(), "Sample has trailing data");
            WorkerRequest::Sample {
                authored_health,
                house_blackout,
                tick,
            }
        }
        RequestMetadata::Close => {
            ensure!(bytes.is_empty(), "Close has trailing data");
            WorkerRequest::Close
        }
    };
    validate_request(&request)?;
    if let WorkerRequest::Open { map, .. } = &mut request {
        map.try_reserve_exact(bytes.len())
            .context("Reserve decoded map")?;
        map.extend_from_slice(bytes);
    }
    Ok((envelope.language, request))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageHeader {
    name: String,
    source: String,
    palette: String,
    palette_source: String,
    index: usize,
    count: usize,
    offset: [i32; 2],
    width: u32,
    height: u32,
    has_model_remap_gain: bool,
}
impl ImageHeader {
    fn new(image: &DecodedImage) -> Self {
        let i = &image.info;
        Self {
            name: i.name.clone(),
            source: i.source.clone(),
            palette: i.palette.clone(),
            palette_source: i.palette_source.clone(),
            index: i.index,
            count: i.count,
            offset: i.offset,
            width: i.width,
            height: i.height,
            has_model_remap_gain: image.model_remap_gain.is_some(),
        }
    }
    fn layout(&self) -> Result<(usize, usize)> {
        ensure!(
            self.width != 0 && self.height != 0,
            "Empty worker image dimensions"
        );
        ensure!(
            self.count != 0 && self.index < self.count,
            "Invalid worker image frame index"
        );
        for text in [
            &self.name,
            &self.source,
            &self.palette,
            &self.palette_source,
        ] {
            ensure!(text.len() <= 8192, "Worker image metadata string too long");
        }
        let width = i32::try_from(self.width).context("Image width exceeds coordinate range")?;
        let height = i32::try_from(self.height).context("Image height exceeds coordinate range")?;
        self.offset[0]
            .checked_add(width)
            .context("Image X extent overflow")?;
        self.offset[1]
            .checked_add(height)
            .context("Image Y extent overflow")?;
        let pixels = (self.width as usize)
            .checked_mul(self.height as usize)
            .context("Image pixel count overflow")?;
        let bytes = pixels
            .checked_mul(if self.has_model_remap_gain { 9 } else { 5 })
            .context("Image byte count overflow")?;
        ensure!(bytes <= MAX_IMAGE_BYTES, "Worker image exceeds byte budget");
        Ok((pixels, bytes))
    }
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ResponseMetadata {
    Opened {
        protocol_version: u32,
        id: String,
        revision: String,
    },
    Sample {
        tick: u32,
        body_frame: i32,
        damaged: bool,
        slots: Vec<WorkerSlot>,
        body: Box<ImageHeader>,
        shadow: Option<Box<ImageHeader>>,
    },
    Closed,
    Error {
        message: String,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponseEnvelope {
    version: u32,
    response: ResponseMetadata,
}

fn validate_slots(tick: u32, slots: &[WorkerSlot]) -> Result<()> {
    ensure!(
        tick <= MAX_BUILDING_ANIMATION_TICKS && slots.len() <= MAX_BUILDING_ANIMATION_SLOTS,
        "Invalid sample limits"
    );
    let mut seen = [false; 256];
    for slot in slots {
        ensure!(
            !std::mem::replace(&mut seen[usize::from(slot.native_slot)], true),
            "Duplicate native slot"
        );
        let s = &slot.sample;
        ensure!(
            s.requested_tick == tick
                && s.ticks_advanced <= tick
                && s.binary_frame == s.ticks_advanced,
            "Inconsistent native sample time"
        );
        ensure!(
            !s.metadata.animation_type.is_empty()
                && s.metadata.animation_type.len() <= 256
                && s.metadata.raw_shp_frame_count > 0,
            "Invalid native sample metadata"
        );
        let expected = s
            .frame
            .filter(|&f| f >= 0 && f < s.metadata.raw_shp_frame_count)
            .map(|f| f as usize);
        ensure!(
            s.drawable_frame == expected,
            "Inconsistent drawable native frame"
        );
    }
    Ok(())
}
fn check_image(image: &DecodedImage) -> Result<usize> {
    let header = ImageHeader::new(image);
    let (pixels, bytes) = header.layout()?;
    ensure!(
        image.indices.len() == pixels && image.rgba.len() == pixels * 4,
        "Image array length mismatch"
    );
    if let Some(gain) = &image.model_remap_gain {
        ensure!(
            gain.len() == pixels && gain.iter().all(|value| value.is_finite()),
            "Invalid image remap gain"
        );
    }
    Ok(bytes)
}
fn metadata(response: &WorkerResponse) -> Result<(ResponseMetadata, usize)> {
    Ok(match response {
        WorkerResponse::Opened {
            protocol_version,
            id,
            revision,
        } => {
            ensure!(
                *protocol_version == PROTOCOL_VERSION
                    && !id.is_empty()
                    && id.len() <= 256
                    && !revision.is_empty()
                    && revision.len() <= 1024,
                "Invalid Open acknowledgement"
            );
            (
                ResponseMetadata::Opened {
                    protocol_version: *protocol_version,
                    id: id.clone(),
                    revision: revision.clone(),
                },
                0,
            )
        }
        WorkerResponse::Sample(s) => {
            validate_slots(s.tick, &s.slots)?;
            let bytes = check_image(&s.body)?
                .checked_add(s.shadow.as_ref().map(check_image).transpose()?.unwrap_or(0))
                .context("Image budget overflow")?;
            ensure!(
                bytes <= MAX_IMAGE_BYTES,
                "Combined sample images exceed byte budget"
            );
            (
                ResponseMetadata::Sample {
                    tick: s.tick,
                    body_frame: s.body_frame,
                    damaged: s.damaged,
                    slots: s.slots.clone(),
                    body: Box::new(ImageHeader::new(&s.body)),
                    shadow: s
                        .shadow
                        .as_ref()
                        .map(|image| Box::new(ImageHeader::new(image))),
                },
                bytes,
            )
        }
        WorkerResponse::Closed => (ResponseMetadata::Closed, 0),
        WorkerResponse::Error { message } => {
            ensure!(
                message.len() <= MAX_ERROR_BYTES,
                "Worker error exceeds limit"
            );
            (
                ResponseMetadata::Error {
                    message: message.clone(),
                },
                0,
            )
        }
    })
}
fn append_image(out: &mut Vec<u8>, image: &DecodedImage) {
    out.extend_from_slice(&image.indices);
    out.extend_from_slice(&image.rgba);
    if let Some(gain) = &image.model_remap_gain {
        for value in gain {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
}
/// Payload: u32 JSON metadata length, UTF-8 versioned metadata, then binary
/// body indices/RGBA/optional LE f32 gains, followed by optional shadow likewise.
pub fn encode_response(response: &WorkerResponse) -> Result<Vec<u8>> {
    let (response_metadata, binary_bytes) = metadata(response)?;
    let json = json_bytes(
        &ResponseEnvelope {
            version: PROTOCOL_VERSION,
            response: response_metadata,
        },
        MAX_METADATA_BYTES,
    )?;
    let total = 4 + json.len() + binary_bytes;
    ensure!(total <= MAX_RESPONSE_BYTES, "Response exceeds wire budget");
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    if let WorkerResponse::Sample(s) = response {
        append_image(&mut out, &s.body);
        if let Some(shadow) = &s.shadow {
            append_image(&mut out, shadow);
        }
    }
    Ok(out)
}
fn take<'a>(bytes: &mut &'a [u8], length: usize) -> Result<&'a [u8]> {
    ensure!(length <= bytes.len(), "Truncated worker payload");
    let (first, rest) = bytes.split_at(length);
    *bytes = rest;
    Ok(first)
}
fn decode_image(header: ImageHeader, bytes: &mut &[u8]) -> Result<DecodedImage> {
    let (pixels, _) = header.layout()?;
    let indices = take(bytes, pixels)?.to_vec();
    let rgba = take(bytes, pixels * 4)?.to_vec();
    let model_remap_gain = if header.has_model_remap_gain {
        let values = take(bytes, pixels * 4)?;
        let gain: Vec<_> = values
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| f32::from_le_bytes(*word))
            .collect();
        ensure!(
            gain.iter().all(|value| value.is_finite()),
            "Nonfinite worker image gain"
        );
        Some(gain)
    } else {
        None
    };
    Ok(DecodedImage {
        indices,
        rgba,
        model_remap_gain,
        info: AssetInfo {
            name: header.name,
            source: header.source,
            palette: header.palette,
            palette_source: header.palette_source,
            index: header.index,
            count: header.count,
            offset: header.offset,
            width: header.width,
            height: header.height,
        },
    })
}
pub fn decode_response(payload: &[u8]) -> Result<WorkerResponse> {
    ensure!(
        payload.len() >= 4 && payload.len() <= MAX_RESPONSE_BYTES,
        "Invalid response size"
    );
    let mut bytes = payload;
    let length =
        u32::from_le_bytes(take(&mut bytes, 4)?.try_into().expect("four-byte length")) as usize;
    ensure!(
        length != 0 && length <= MAX_METADATA_BYTES,
        "Invalid response metadata length"
    );
    let envelope: ResponseEnvelope =
        serde_json::from_slice(take(&mut bytes, length)?).context("Decode response metadata")?;
    ensure!(
        envelope.version == PROTOCOL_VERSION,
        "Unsupported worker response version"
    );
    let response = match envelope.response {
        ResponseMetadata::Sample {
            tick,
            body_frame,
            damaged,
            slots,
            body,
            shadow,
        } => {
            validate_slots(tick, &slots)?;
            // Validate all layouts, total budget and available bytes BEFORE any
            // image allocation, including a possibly malicious second image.
            let total = body
                .layout()?
                .1
                .checked_add(
                    shadow
                        .as_ref()
                        .map(|header| header.layout())
                        .transpose()?
                        .map_or(0, |layout| layout.1),
                )
                .context("Image budget overflow")?;
            ensure!(
                total <= MAX_IMAGE_BYTES && total == bytes.len(),
                "Invalid sample binary byte count"
            );
            WorkerResponse::Sample(Box::new(WorkerSample {
                tick,
                body_frame,
                damaged,
                slots,
                body: decode_image(*body, &mut bytes)?,
                shadow: shadow
                    .map(|header| decode_image(*header, &mut bytes))
                    .transpose()?,
            }))
        }
        ResponseMetadata::Opened {
            protocol_version,
            id,
            revision,
        } => WorkerResponse::Opened {
            protocol_version,
            id,
            revision,
        },
        ResponseMetadata::Closed => WorkerResponse::Closed,
        ResponseMetadata::Error { message } => WorkerResponse::Error { message },
    };
    ensure!(bytes.is_empty(), "Trailing worker response bytes");
    // Also validates acknowledgement/error bounds and decoded arrays.
    metadata(&response)?;
    Ok(response)
}

fn open_session(
    source: WorkerSource,
    map: Vec<u8>,
    multiplayer: bool,
    mode: Option<String>,
    extra_art: Option<String>,
    id: String,
) -> Result<BuildingActivitySession> {
    let mut install =
        Install::open_with_resources(&source.directory, source.resources.clone(), &|| false)?;
    ensure!(
        install.revision.id() == source.revision,
        "Worker resource revision mismatch; refresh resources"
    );
    // Match scene::load_scene_bytes: map syntax belongs to the selected
    // installation, not this thread's previous source or launch default.
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
    // Native LoadFromStraw drops an unterminated final line and zero-extends
    // narrow bytes; do not introduce UTF-8/lossy text conversion here.
    let map = IniFile::from_bytes(&map)?;
    let header = vera20k_core::map::map_file::parse_header(&map)?;
    ensure!(
        header.theater.eq_ignore_ascii_case(&source.theater),
        "Map/source theater mismatch"
    );
    ensure!(
        vera20k_core::map::theater::map_requests_bundled_ice(&header.theater, &map)
            == source.bundled_ice,
        "Map/source bundled ice mismatch"
    );
    if source.bundled_ice {
        // Use the production scenario activation: it rebuilds manager,
        // theater, catalog and Install caches together and retains its lease.
        // Bundled-ice requests supply a real map, not an invented header-only
        // MapFile; native parsing remains isolated by the parent Job/timeout.
        let scenario = vera20k_core::map::map_file::MapFile::from_ini(map.clone())?;
        install.activate_scenario_theater(&scenario)?;
    } else {
        install.activate_theater(&source.theater)?;
    }
    ensure!(
        install.theater_name.eq_ignore_ascii_case(&source.theater)
            && install.theater.uses_bundled_ice() == source.bundled_ice,
        "Worker activated wrong theater"
    );
    let mode = mode.as_deref().map(IniFile::from_str);
    BuildingActivitySession::open(
        Arc::new(install),
        &map,
        multiplayer,
        mode.as_ref(),
        extra_art.as_deref(),
        &id,
        &|| false,
    )
}
fn owned_sample(sample: BuildingActivitySample) -> WorkerSample {
    WorkerSample {
        tick: sample.tick,
        body_frame: sample.body_frame,
        damaged: sample.damaged,
        slots: sample
            .slots
            .into_iter()
            .map(|slot| WorkerSlot {
                native_slot: slot.native_slot,
                sample: slot.sample,
            })
            .collect(),
        body: Arc::unwrap_or_clone(sample.pose.body),
        shadow: sample.pose.shadow.map(Arc::unwrap_or_clone),
    }
}
fn error_response(error: &anyhow::Error) -> WorkerResponse {
    let mut message = format!("{error:#}");
    if message.len() > MAX_ERROR_BYTES {
        let mut end = MAX_ERROR_BYTES;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
    }
    WorkerResponse::Error { message }
}
#[derive(Default)]
struct ChildState {
    session: Option<BuildingActivitySession>,
}
impl ChildState {
    fn handle(&mut self, request: WorkerRequest) -> Result<WorkerResponse> {
        // Revoke even if validation itself fails; never keep an old owner
        // alive behind a rejected replacement Open.
        if matches!(&request, WorkerRequest::Open { .. }) {
            self.session = None;
        }
        validate_request(&request)?;
        match request {
            WorkerRequest::Open {
                source,
                map,
                multiplayer,
                mode,
                extra_art,
                id,
            } => {
                let session = open_session(*source, map, multiplayer, mode, extra_art, id)?;
                let response = WorkerResponse::Opened {
                    protocol_version: PROTOCOL_VERSION,
                    id: session.building_type().to_owned(),
                    revision: session.revision().id(),
                };
                self.session = Some(session);
                Ok(response)
            }
            WorkerRequest::Sample {
                authored_health,
                house_blackout,
                tick,
            } => {
                let session = self
                    .session
                    .as_ref()
                    .context("Worker has no open building session")?;
                Ok(WorkerResponse::Sample(Box::new(owned_sample(
                    session.sample(authored_health, house_blackout, tick, &|| false)?,
                ))))
            }
            WorkerRequest::Close => {
                self.session = None;
                Ok(WorkerResponse::Closed)
            }
        }
    }
}

/// Serve requests sequentially, retaining at most one actual session. Clean EOF
/// between frames is normal; partial frames or non-increasing sequences abort.
/// Close sends its acknowledgement, releases the session and ends the child.
pub fn serve(reader: &mut impl Read, writer: &mut impl Write) -> Result<()> {
    let mut state = ChildState::default();
    let mut previous = 0;
    loop {
        let mut first = [0];
        let count = loop {
            match reader.read(&mut first) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => break result?,
            }
        };
        if count == 0 {
            return Ok(());
        }
        let frame = read_frame(&mut first.as_slice().chain(&mut *reader), MAX_REQUEST_BYTES)?;
        ensure!(
            frame.sequence > previous,
            "Worker sequences must strictly increase"
        );
        previous = frame.sequence;
        let parsed = decode_localized_request(&frame.payload);
        let language = parsed
            .as_ref()
            .map_or(Language::default(), |(lang, _)| *lang);
        let _language = ra2_map_i18n::enter(language);
        let result = match parsed {
            Ok((_, request)) => state.handle(request),
            Err(error) => {
                state.session = None;
                Err(error)
            }
        };
        let response = result.unwrap_or_else(|error| error_response(&error));
        let close = matches!(response, WorkerResponse::Closed);
        let payload =
            encode_response(&response).or_else(|error| encode_response(&error_response(&error)))?;
        write_frame(
            writer,
            &Frame {
                sequence: frame.sequence,
                payload,
            },
            MAX_RESPONSE_BYTES,
        )?;
        if close {
            return Ok(());
        }
    }
}

pub fn run_stdio() -> Result<()> {
    // No installation/resource operation before serve receives a request.
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(&mut stdin.lock(), &mut stdout.lock())
}

#[cfg(test)]
#[path = "building_activity_worker/tests.rs"]
mod tests;
