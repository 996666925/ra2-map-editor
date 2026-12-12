//! Bounded CPU audio decoding against the locked VERA core codecs.
//!
//! The caller owns resource identity, bounded VFS reads and BAG/IDX pairing.
//! BAG decoding receives exactly one entry's payload.
//! Samples keep the core's native rate/channel layout and use i16 / 32768.0.
use anyhow::{Context, Result, bail, ensure};
use std::{mem::size_of, ops::Range, sync::Arc};
pub use vera20k_core::assets::audio_bag::AudioBagEntry;
use vera20k_core::assets::{
    aud_file,
    ima_adpcm::{ImaAdpcmState, ImaBlockDecoder, decode_nibbles},
    opus_file::{OPUS_SAMPLE_RATE, OpusStream},
    wav_file::{WavFile, WavPcmCursor},
};

#[derive(Clone, Debug)]
pub struct AudioClip {
    pub samples: Arc<[f32]>,
    pub sample_rate: u32,
    pub channels: u16,
    pub metadata: AudioMetadata,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioFormat {
    Wav,
    Aud,
    Opus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodec {
    Pcm8,
    Pcm16,
    ImaAdpcm,
    /// The locked core's format-1 implementation. Retail parity is unverified.
    Westwood,
    Opus,
}

#[derive(Clone, Debug)]
pub enum AudioSelection {
    File(AudioFormat),
    /// Payload starts at the selected entry and has exactly entry.size bytes.
    BagEntry(AudioBagEntry),
}

pub type Selection = AudioSelection;

#[derive(Clone, Debug)]
pub struct AudioMetadata {
    pub codec: AudioCodec,
    pub input_bytes: usize,
    pub decoded_frames: u64,
    pub duration_seconds: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioLimits {
    pub max_input_bytes: usize,
    pub max_pcm_bytes: usize,
    /// Bytes in the returned f32 samples, including every interleaved channel.
    pub max_sample_bytes: usize,
    /// Logical peak of input + PCM + two f32 buffers + codec workspace.
    /// Includes the Vec-to-Arc transition. Allocator bookkeeping and stack are
    /// excluded. Opus has a conservative fixed workspace reservation below.
    pub max_working_bytes: usize,
    pub max_directory_entries: usize,
    /// Directory allocation, separate from the borrowed IDX input.
    pub max_directory_bytes: usize,
}

impl Default for AudioLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 64 * 1024 * 1024,
            max_pcm_bytes: 128 * 1024 * 1024,
            max_sample_bytes: 256 * 1024 * 1024,
            max_working_bytes: 512 * 1024 * 1024,
            max_directory_entries: 65_536,
            max_directory_bytes: 16 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BagLayout {
    Stock,
    /// Matches the installed Ares reader's DWORD0 stride branch.
    Ares,
}

#[derive(Clone, Debug)]
pub struct BagDirectory {
    entries: Vec<AudioBagEntry>,
    bag_len: u64,
}

impl BagDirectory {
    /// Names are uppercased and sorted as in the core. Duplicate names remain
    /// separate entries. The selected index identifies its exact entry.
    pub fn entries(&self) -> &[AudioBagEntry] {
        &self.entries
    }

    pub fn entry_range(&self, index: usize) -> Result<Range<u64>> {
        let entry = self
            .entries
            .get(index)
            .context("BAG entry index out of range")?;
        bag_range(entry.offset, entry.size, self.bag_len)
    }
}

/// Parses metadata without retaining or copying any BAG bytes. Every range is
/// checked before directory allocation. Trailing IDX bytes are allowed by core.
pub fn parse_bag_directory(
    idx: &[u8],
    bag_len: u64,
    layout: BagLayout,
    limits: AudioLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<BagDirectory> {
    check(cancelled)?;
    ensure!(
        idx.len() <= limits.max_input_bytes,
        "IDX input exceeds byte budget"
    );
    ensure!(
        idx.len() <= limits.max_working_bytes,
        "IDX input exceeds working budget"
    );
    let header = idx.get(..12).context("truncated IDX header")?;
    let first = word32(header, 0);
    let version = word32(header, 4);
    let stride = match layout {
        BagLayout::Stock => match version {
            1 => 32,
            2 => 36,
            _ => bail!("unsupported stock IDX version {version}"),
        },
        BagLayout::Ares if first == 1 => 32,
        BagLayout::Ares => 36,
    };
    let count = word32(header, 8) as usize;
    ensure!(
        count <= limits.max_directory_entries,
        "IDX entry count exceeds budget"
    );
    let table_bytes = count
        .checked_mul(stride)
        .context("IDX table size overflow")?;
    let table = idx
        .get(12..)
        .and_then(|data| data.get(..table_bytes))
        .context("truncated IDX entry table")?;
    // A 16-byte invalid UTF-8 name expands to at most 48 bytes. Count both
    // temporary lossy/uppercase strings, stored names and sort workspace.
    let directory_bytes = count
        .checked_mul(2 * size_of::<AudioBagEntry>() + 96)
        .context("IDX metadata size overflow")?;
    ensure!(
        directory_bytes <= limits.max_directory_bytes,
        "IDX metadata exceeds directory budget"
    );
    let peak = idx
        .len()
        .checked_add(directory_bytes)
        .context("IDX working size overflow")?;
    ensure!(
        peak <= limits.max_working_bytes,
        "IDX metadata exceeds working budget"
    );
    for raw in table.chunks_exact(stride) {
        check(cancelled)?;
        bag_range(word32(raw, 16), word32(raw, 20), bag_len)?;
    }
    let mut entries = Vec::new();
    entries
        .try_reserve_exact(count)
        .context("cannot allocate IDX directory")?;
    for raw in table.chunks_exact(stride) {
        check(cancelled)?;
        let end = raw[..16].iter().position(|&b| b == 0).unwrap_or(16);
        entries.push(AudioBagEntry {
            name: String::from_utf8_lossy(&raw[..end]).to_ascii_uppercase(),
            offset: word32(raw, 16),
            size: word32(raw, 20),
            sample_rate: word32(raw, 24),
            flags: word32(raw, 28),
            chunk_size: if stride == 36 { word32(raw, 32) } else { 0 },
        });
    }
    // Uppercase names permit the same case-insensitive ordering without the
    // core comparator's per-comparison uppercase allocations.
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    check(cancelled)?;
    Ok(BagDirectory { entries, bag_len })
}

fn bag_range(offset: u32, size: u32, bag_len: u64) -> Result<Range<u64>> {
    let start = u64::from(offset);
    let end = start + u64::from(size);
    ensure!(
        end <= bag_len,
        "BAG entry range {start}..{end} exceeds container length {bag_len}"
    );
    Ok(start..end)
}

/// Preflight checks precede sample allocation. Malformed/truncated payloads are
/// errors, including core streaming APIs' otherwise indistinguishable early EOF.
/// Cancellation is checked between PCM runs, IMA blocks, AUD runs and Opus calls.
pub fn decode(
    bytes: &[u8],
    selection: &AudioSelection,
    limits: AudioLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<AudioClip> {
    check(cancelled)?;
    ensure!(
        bytes.len() <= limits.max_input_bytes,
        "audio input exceeds byte budget"
    );
    ensure!(
        bytes.len() <= limits.max_working_bytes,
        "audio input exceeds working budget"
    );
    let plan = plan(bytes, selection, limits, cancelled)?;
    ensure!(
        matches!(plan.channels, 1 | 2),
        "unsupported audio channel count {}",
        plan.channels
    );
    ensure!(plan.sample_rate != 0, "audio sample rate is zero");
    ensure!(
        !plan.playable_samples.is_empty(),
        "audio contains no playable samples"
    );
    ensure!(
        plan.expected_samples
            .is_multiple_of(usize::from(plan.channels)),
        "audio ends with an incomplete interleaved frame"
    );
    sample_budget(bytes.len(), plan.sample_bound, plan.workspace, limits)?;
    let mut pcm = Vec::new();
    pcm.try_reserve_exact(plan.sample_bound)
        .context("cannot allocate audio PCM")?;
    match plan.payload {
        Payload::Pcm(data, bits) => {
            let mut cursor = WavPcmCursor::pcm(bits).context("unsupported PCM bit depth")?;
            loop {
                check(cancelled)?;
                if !cursor.decode_next(data, &mut pcm) {
                    break;
                }
                ensure!(
                    pcm.len() <= plan.sample_bound,
                    "PCM exceeded preflight sample bound"
                );
            }
        }
        Payload::Ima(data, align) => {
            let mut cursor = ImaBlockDecoder::new(plan.channels, align);
            loop {
                check(cancelled)?;
                if !cursor.decode_next(data, &mut pcm) {
                    break;
                }
                ensure!(
                    pcm.len() <= plan.sample_bound,
                    "IMA exceeded preflight sample bound"
                );
            }
        }
        Payload::Aud(data, format) => {
            let mut state = ImaAdpcmState::new();
            aud_chunks(data, cancelled, |chunk| {
                if format == 99 {
                    for run in chunk.chunks(1024) {
                        check(cancelled)?;
                        decode_nibbles(run, &mut state, &mut pcm);
                    }
                } else {
                    westwood(chunk, Some(&mut pcm), cancelled)?;
                }
                ensure!(
                    pcm.len() <= plan.sample_bound,
                    "AUD exceeded preflight sample bound"
                );
                Ok(())
            })?;
        }
        Payload::Opus(data) => {
            let normalized = untrimmed_opus(
                data,
                plan.sample_bound / usize::from(plan.channels),
                cancelled,
            )?;
            let mut stream = OpusStream::open(normalized.as_slice())
                .context("invalid or unsupported Ogg Opus headers")?;
            ensure!(
                stream.channels() == plan.channels,
                "Opus channel preflight mismatch"
            );
            loop {
                check(cancelled)?;
                if !stream.decode_next(&mut pcm) {
                    break;
                }
                ensure!(
                    pcm.len() <= plan.sample_bound,
                    "Opus exceeded preflight sample bound"
                );
            }
        }
    }
    check(cancelled)?;
    ensure!(
        pcm.len() == plan.expected_samples,
        "audio decoder ended early or disagreed with preflight: expected {} samples, decoded {}",
        plan.expected_samples,
        pcm.len()
    );
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(plan.playable_samples.len())
        .context("cannot allocate f32 audio samples")?;
    for run in pcm[plan.playable_samples].chunks(4096) {
        check(cancelled)?;
        samples.extend(run.iter().map(|&sample| f32::from(sample) / 32768.0));
    }
    // The working ledger includes simultaneous PCM, Vec<f32> and Arc<[f32]>.
    let samples: Arc<[f32]> = samples.into();
    check(cancelled)?;
    let decoded_frames = (samples.len() / usize::from(plan.channels)) as u64;
    Ok(AudioClip {
        samples,
        sample_rate: plan.sample_rate,
        channels: plan.channels,
        metadata: AudioMetadata {
            codec: plan.codec,
            input_bytes: bytes.len(),
            decoded_frames,
            duration_seconds: decoded_frames as f64 / f64::from(plan.sample_rate),
        },
    })
}

struct Plan<'a> {
    payload: Payload<'a>,
    codec: AudioCodec,
    sample_rate: u32,
    channels: u16,
    sample_bound: usize,
    expected_samples: usize,
    playable_samples: Range<usize>,
    workspace: usize,
}

enum Payload<'a> {
    Pcm(&'a [u8], u16),
    Ima(&'a [u8], u32),
    Aud(&'a [u8], u8),
    Opus(&'a [u8]),
}

fn plan<'a>(
    bytes: &'a [u8],
    selection: &AudioSelection,
    limits: AudioLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<Plan<'a>> {
    match selection {
        AudioSelection::File(AudioFormat::Wav) => {
            let wav = WavFile::parse(bytes).context("invalid WAV header")?;
            check(cancelled)?;
            ensure!(
                wav.data.len() == wav.declared_data_len as usize,
                "truncated WAV data chunk"
            );
            ensure!(
                matches!(wav.channels, 1 | 2),
                "unsupported WAV channel count {}",
                wav.channels
            );
            match wav.format_tag {
                1 => {
                    let plan =
                        pcm_plan(wav.data, wav.bits_per_sample, wav.sample_rate, wav.channels)?;
                    ensure!(
                        usize::from(wav.block_align)
                            == usize::from(wav.channels) * usize::from(wav.bits_per_sample / 8),
                        "invalid WAV PCM block alignment"
                    );
                    Ok(plan)
                }
                0x11 => {
                    ensure!(
                        wav.bits_per_sample == 4,
                        "unsupported WAV IMA bit depth {}",
                        wav.bits_per_sample
                    );
                    ima_plan(
                        wav.data,
                        u32::from(wav.block_align),
                        wav.sample_rate,
                        wav.channels,
                        cancelled,
                    )
                }
                tag => bail!("unsupported WAV format tag {tag:#x}"),
            }
        }
        AudioSelection::BagEntry(entry) => {
            ensure!(
                bytes.len() == entry.size as usize,
                "BAG decode requires the exact entry slice ({} bytes)",
                entry.size
            );
            if entry.is_ima_adpcm() {
                ima_plan(
                    bytes,
                    entry.chunk_size,
                    entry.sample_rate,
                    entry.channels(),
                    cancelled,
                )
            } else {
                pcm_plan(
                    bytes,
                    if entry.is_16bit() { 16 } else { 8 },
                    entry.sample_rate,
                    entry.channels(),
                )
            }
        }
        AudioSelection::File(AudioFormat::Aud) => {
            let header = aud_file::parse_header(bytes).context("truncated AUD header")?;
            ensure!(
                matches!(header.format, 1 | 99),
                "unsupported AUD format {}",
                header.format
            );
            let mut samples = 0usize;
            aud_chunks(&bytes[12..], cancelled, |chunk| {
                let produced = if header.format == 99 {
                    chunk
                        .len()
                        .checked_mul(2)
                        .context("AUD expansion overflow")?
                } else {
                    westwood(chunk, None, cancelled)?
                };
                samples = samples
                    .checked_add(produced)
                    .context("AUD sample count overflow")?;
                sample_budget(bytes.len(), samples, 0, limits)
            })?;
            // Core decodes present nibbles/runs. Both header.output_size and
            // chunk output sizes are advisory, including retail +2-byte cases.
            Ok(Plan {
                payload: Payload::Aud(&bytes[12..], header.format),
                codec: if header.format == 99 {
                    AudioCodec::ImaAdpcm
                } else {
                    AudioCodec::Westwood
                },
                sample_rate: u32::from(header.sample_rate),
                channels: header.channels(),
                sample_bound: samples,
                expected_samples: samples,
                playable_samples: 0..samples,
                workspace: 0,
            })
        }
        AudioSelection::File(AudioFormat::Opus) => opus_plan(bytes, limits, cancelled),
    }
}

fn pcm_plan(data: &[u8], bits: u16, sample_rate: u32, channels: u16) -> Result<Plan<'_>> {
    let (width, codec) = match bits {
        8 => (1, AudioCodec::Pcm8),
        16 => (2, AudioCodec::Pcm16),
        _ => bail!("unsupported PCM bit depth {bits}"),
    };
    ensure!(data.len().is_multiple_of(width), "truncated PCM sample");
    let samples = data.len() / width;
    Ok(Plan {
        payload: Payload::Pcm(data, bits),
        codec,
        sample_rate,
        channels,
        sample_bound: samples,
        expected_samples: samples,
        playable_samples: 0..samples,
        workspace: 0,
    })
}

fn ima_plan<'a>(
    data: &'a [u8],
    align: u32,
    sample_rate: u32,
    channels: u16,
    cancelled: &dyn Fn() -> bool,
) -> Result<Plan<'a>> {
    let channels_usize = usize::from(channels);
    let preamble = 4 * channels_usize;
    let group = preamble;
    let stride = align as usize;
    ensure!(
        matches!(channels, 1 | 2),
        "unsupported IMA channel count {channels}"
    );
    ensure!(stride >= preamble, "invalid IMA block alignment {align}");
    let mut samples = 0usize;
    let mut workspace = 0;
    for pos in (0..data.len()).step_by(stride) {
        check(cancelled)?;
        let real_len = stride.min(data.len() - pos);
        let block_len = if real_len == stride {
            stride
        } else if pos >= stride {
            workspace = stride;
            stride
        } else {
            ensure!(real_len >= preamble, "truncated IMA predictor header");
            preamble + (real_len - preamble) / group * group
        };
        ensure!(
            (block_len - preamble).is_multiple_of(group),
            "invalid IMA payload group alignment"
        );
        // Validate the exact stale-byte padded header used by core, without
        // allocating a stride-sized temporary during preflight.
        let byte = |at: usize| {
            if at < real_len {
                data[pos + at]
            } else {
                data[pos - stride + at]
            }
        };
        for channel in 0..channels_usize {
            ensure!(
                byte(channel * 4 + 2) <= 88 && byte(channel * 4 + 3) == 0,
                "invalid IMA predictor state at block offset {pos}"
            );
        }
        let produced = (block_len - preamble)
            .checked_mul(2)
            .and_then(|n| n.checked_add(channels_usize))
            .context("IMA block expansion overflow")?;
        samples = samples
            .checked_add(produced)
            .context("IMA sample count overflow")?;
    }
    Ok(Plan {
        payload: Payload::Ima(data, align),
        codec: AudioCodec::ImaAdpcm,
        sample_rate,
        channels,
        sample_bound: samples,
        expected_samples: samples,
        playable_samples: 0..samples,
        // Two channel states plus a possible end-of-stream padded block.
        workspace: workspace
            .checked_add(64)
            .context("IMA workspace overflow")?,
    })
}

fn aud_chunks(
    mut data: &[u8],
    cancelled: &dyn Fn() -> bool,
    mut visit: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    while !data.is_empty() {
        check(cancelled)?;
        let header = data.get(..8).context("truncated AUD chunk header")?;
        let size = usize::from(u16::from_le_bytes([header[0], header[1]]));
        ensure!(word32(header, 4) == 0x0000_deaf, "invalid AUD chunk magic");
        let chunk = data
            .get(8..8 + size)
            .context("truncated AUD chunk payload")?;
        visit(chunk)?;
        data = &data[8 + size..];
    }
    Ok(())
}

// Format 1's helper is private in locked core. This is its input-driven run
// algorithm, with strict truncated-run errors and checkpoints. Predictor state
// resets per chunk exactly as in aud_file::decode_ws_compressed_chunk.
fn westwood(
    data: &[u8],
    mut output: Option<&mut Vec<i16>>,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize> {
    let mut pos = 0;
    let mut samples = 0usize;
    let mut sample = 0i16;
    while pos < data.len() {
        check(cancelled)?;
        let control = data[pos];
        pos += 1;
        let count = usize::from(control & 63);
        let mode = control >> 6;
        let raw_count = if matches!(mode, 1 | 2) { count } else { 0 };
        let raw = data
            .get(pos..pos + raw_count)
            .context("truncated Westwood AUD run")?;
        pos += raw_count;
        let produced = match mode {
            0 | 1 => count,
            2 => count * 2,
            _ => 1,
        };
        samples = samples
            .checked_add(produced)
            .context("Westwood AUD expansion overflow")?;
        if let Some(out) = output.as_deref_mut() {
            match mode {
                0 => out.resize(out.len() + count, sample),
                1 => {
                    for &value in raw {
                        sample = (i16::from(value) - 128) * 256;
                        out.push(sample);
                    }
                }
                2 => {
                    for &value in raw {
                        sample = sample.saturating_add((i16::from(value & 15) - 8) * 16);
                        out.push(sample);
                        sample = sample.saturating_add((i16::from(value >> 4) - 8) * 16);
                        out.push(sample);
                    }
                }
                _ => {
                    sample = (i16::from(control & 63) - 32) * 512;
                    out.push(sample);
                }
            }
        }
    }
    Ok(samples)
}

fn sample_budget(
    input: usize,
    samples: usize,
    workspace: usize,
    limits: AudioLimits,
) -> Result<()> {
    let pcm = samples
        .checked_mul(size_of::<i16>())
        .context("PCM byte count overflow")?;
    let floats = samples
        .checked_mul(size_of::<f32>())
        .context("f32 byte count overflow")?;
    ensure!(
        pcm <= limits.max_pcm_bytes,
        "decoded PCM exceeds byte budget"
    );
    ensure!(
        floats <= limits.max_sample_bytes,
        "decoded f32 samples exceed byte budget"
    );
    let peak = floats
        .checked_mul(2)
        .and_then(|n| n.checked_add(pcm))
        .and_then(|n| n.checked_add(input))
        .and_then(|n| n.checked_add(workspace))
        .and_then(|n| n.checked_add(2 * size_of::<usize>()))
        .context("audio working byte count overflow")?;
    ensure!(
        peak <= limits.max_working_bytes,
        "audio expansion exceeds working byte budget"
    );
    Ok(())
}

fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), "audio preview cancelled");
    Ok(())
}

fn word32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

// Core's decoder has fixed mono/stereo state and <=5760 frames per packet.
// Reserve workspace conservatively for that state, Ogg page/packet Vec growth,
// lossy UTF-8 tag strings and up to 1 MiB of comment packets. This is a logical
// ledger allowance for buffers and codec state. Allocator overhead is separate.
const OPUS_WORKSPACE: usize = 32 * 1024 * 1024;
const MAX_OPUS_HEADER_BYTES: usize = 1024 * 1024;
const MAX_OPUS_AUDIO_PACKET_BYTES: usize = 64 * 1024;

fn opus_plan<'a>(
    bytes: &'a [u8],
    limits: AudioLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<Plan<'a>> {
    let workspace = OPUS_WORKSPACE
        .checked_add(bytes.len())
        .context("Opus workspace overflow")?;
    sample_budget(bytes.len(), 0, workspace, limits)?;
    let mut pos = 0usize;
    let mut serial = None;
    let mut sequence = 0u32;
    let mut packet_len = 0usize;
    let mut prefix = [0u8; 19];
    let mut packets = 0usize;
    let mut frames = 0usize;
    let mut channels = 0u16;
    let mut pre_skip = 0usize;
    let mut previous_granule = 0usize;
    let mut final_granule = None;
    while pos < bytes.len() {
        check(cancelled)?;
        ensure!(
            final_granule.is_none(),
            "chained or trailing Ogg data is unsupported"
        );
        let header = bytes
            .get(pos..pos + 27)
            .context("truncated Ogg page header")?;
        ensure!(
            &header[..4] == b"OggS" && header[4] == 0,
            "invalid Ogg capture or version"
        );
        let flags = header[5];
        ensure!(flags & !7 == 0, "invalid Ogg page flags");
        ensure!(
            (flags & 1 != 0) == (packet_len != 0),
            "Ogg continuation flag disagrees with packet boundary"
        );
        if pos == 0 {
            ensure!(
                flags == 2,
                "Ogg stream must start with a BOS identification page"
            );
            serial = Some(word32(header, 14));
        } else {
            ensure!(flags & 2 == 0, "unexpected Ogg BOS page");
        }
        ensure!(
            Some(word32(header, 14)) == serial,
            "multiplexed Ogg streams are unsupported"
        );
        ensure!(
            word32(header, 18) == sequence,
            "Ogg page sequence discontinuity"
        );
        sequence = sequence.wrapping_add(1);
        let segment_count = usize::from(header[26]);
        ensure!(segment_count > 0, "empty Ogg segment table");
        let laces = bytes
            .get(pos + 27..pos + 27 + segment_count)
            .context("truncated Ogg lacing table")?;
        let body_len: usize = laces.iter().map(|&lace| usize::from(lace)).sum();
        let page_len = 27 + segment_count + body_len;
        let page = bytes
            .get(pos..pos + page_len)
            .context("truncated Ogg page payload")?;
        ensure!(
            ogg_crc(page, cancelled)? == word32(header, 22),
            "Ogg page CRC mismatch"
        );
        let mut body_pos = 27 + segment_count;
        let before_packets = packets;
        for (segment_index, &lace) in laces.iter().enumerate() {
            check(cancelled)?;
            let segment = &page[body_pos..body_pos + usize::from(lace)];
            body_pos += segment.len();
            let keep = prefix.len().saturating_sub(packet_len).min(segment.len());
            if keep > 0 {
                prefix[packet_len..packet_len + keep].copy_from_slice(&segment[..keep]);
            }
            packet_len = packet_len
                .checked_add(segment.len())
                .context("Ogg packet size overflow")?;
            let max_packet = if packets < 2 {
                MAX_OPUS_HEADER_BYTES
            } else {
                MAX_OPUS_AUDIO_PACKET_BYTES
            };
            ensure!(
                packet_len <= max_packet,
                "Ogg packet exceeds preview packet budget"
            );
            if lace == 255 {
                continue;
            }
            // Core discards an empty terminator, including a bare EOS page.
            if packet_len == 0 {
                continue;
            }
            match packets {
                0 => {
                    ensure!(
                        packet_len >= 19 && &prefix[..8] == b"OpusHead",
                        "invalid OpusHead packet"
                    );
                    ensure!(prefix[8] >> 4 == 0, "unsupported OpusHead version");
                    channels = u16::from(prefix[9]);
                    ensure!(
                        matches!(channels, 1 | 2) && prefix[18] == 0,
                        "unsupported Opus channel mapping"
                    );
                    pre_skip = usize::from(u16::from_le_bytes([prefix[10], prefix[11]]));
                    ensure!(
                        pos == 0 && segment_index + 1 == laces.len(),
                        "OpusHead must be alone on first page"
                    );
                }
                1 => {
                    ensure!(
                        packet_len >= 16 && &prefix[..8] == b"OpusTags",
                        "invalid OpusTags packet"
                    );
                    ensure!(
                        segment_index + 1 == laces.len(),
                        "OpusTags must finish its page"
                    );
                }
                _ => {
                    let produced = opus_packet_frames(&prefix, packet_len)?;
                    frames = frames
                        .checked_add(produced)
                        .context("Opus frame count overflow")?;
                    let samples = frames
                        .checked_mul(usize::from(channels))
                        .context("Opus sample count overflow")?;
                    sample_budget(bytes.len(), samples, workspace, limits)?;
                }
            }
            packets += 1;
            packet_len = 0;
            prefix.fill(0);
        }
        let granule = i64::from_le_bytes(header[6..14].try_into().context("invalid Ogg granule")?);
        if flags & 4 != 0 {
            ensure!(
                packet_len == 0 && packets > 2,
                "Ogg EOS has no complete audio or ends inside a packet"
            );
            let granule =
                usize::try_from(granule).context("negative or overflowing Ogg EOS granule")?;
            ensure!(
                granule >= previous_granule && granule >= pre_skip && granule <= frames,
                "Ogg EOS granule disagrees with packet duration"
            );
            final_granule = Some(granule);
        } else if packets > before_packets {
            ensure!(
                granule >= 0 && granule as u64 == frames as u64,
                "Ogg page granule disagrees with packet duration"
            );
            previous_granule = frames;
        } else {
            ensure!(
                granule == -1,
                "Ogg unfinished packet page must have granule -1"
            );
        }
        pos += page_len;
    }
    let final_granule = final_granule.context("Ogg Opus stream has no EOS page")?;
    let channels_usize = usize::from(channels);
    let sample_bound = frames
        .checked_mul(channels_usize)
        .context("Opus sample bound overflow")?;
    let start = pre_skip
        .checked_mul(channels_usize)
        .context("Opus pre-skip overflow")?;
    let end = final_granule
        .checked_mul(channels_usize)
        .context("Opus trimmed length overflow")?;
    Ok(Plan {
        payload: Payload::Opus(bytes),
        codec: AudioCodec::Opus,
        sample_rate: OPUS_SAMPLE_RATE,
        channels,
        sample_bound,
        expected_samples: sample_bound,
        playable_samples: start..end,
        workspace,
    })
}

// RFC 6716 TOC duration at 48 kHz. The packet decoder validates framing and
// entropy data afterwards. Duration bounds prevent any sample Vec growth before
// that validation, and final length agreement catches decode_next's early false.
fn opus_packet_frames(prefix: &[u8; 19], len: usize) -> Result<usize> {
    let toc = prefix[0];
    let config = toc >> 3;
    let per_frame = if config >= 16 {
        120usize << (config & 3)
    } else if config >= 12 {
        480usize << (config & 1)
    } else if config & 3 == 3 {
        2880
    } else {
        480usize << (config & 3)
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => {
            ensure!(len >= 2, "truncated Opus frame count");
            usize::from(prefix[1] & 63)
        }
    };
    let frames = per_frame * count;
    ensure!(
        count > 0 && frames <= 5760,
        "Opus packet duration exceeds 120 ms or has no frames"
    );
    Ok(frames)
}

const OGG_CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn ogg_crc(page: &[u8], cancelled: &dyn Fn() -> bool) -> Result<u32> {
    let mut crc = 0u32;
    for (chunk_index, chunk) in page.chunks(4096).enumerate() {
        check(cancelled)?;
        for (index, &byte) in chunk.iter().enumerate() {
            let at = chunk_index * 4096 + index;
            let byte = if (22..26).contains(&at) { 0 } else { byte };
            crc = (crc << 8) ^ OGG_CRC_TABLE[usize::from((crc >> 24) as u8 ^ byte)];
        }
    }
    Ok(crc)
}

// The core stream returns false for both errors and EOF, including errors in
// packets entirely removed by pre-skip/end-trim. Decode a budgeted copy without
// either trim, require *all* TOC samples, then retain the original playable range.
// Gain and decoder state remain core-owned. Only the first/EOS page CRCs change.
fn untrimmed_opus(bytes: &[u8], frames: usize, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let mut normalized = Vec::new();
    normalized
        .try_reserve_exact(bytes.len())
        .context("cannot allocate bounded Opus input copy")?;
    for chunk in bytes.chunks(4096) {
        check(cancelled)?;
        normalized.extend_from_slice(chunk);
    }
    let mut pos = 0;
    while pos < normalized.len() {
        check(cancelled)?;
        // opus_plan has validated every page, lacing table and range.
        let segments = usize::from(normalized[pos + 26]);
        let body_len: usize = normalized[pos + 27..pos + 27 + segments]
            .iter()
            .map(|&n| usize::from(n))
            .sum();
        let page_len = 27 + segments + body_len;
        let page = &mut normalized[pos..pos + page_len];
        let mut changed = false;
        if pos == 0 {
            let head = 27 + segments;
            page[head + 10..head + 12].fill(0);
            changed = true;
        }
        if page[5] & 4 != 0 {
            let granule = i64::try_from(frames).context("Opus untrimmed granule overflow")?;
            page[6..14].copy_from_slice(&granule.to_le_bytes());
            changed = true;
        }
        if changed {
            let crc = ogg_crc(page, cancelled)?;
            page[22..26].copy_from_slice(&crc.to_le_bytes());
        }
        pos += page_len;
    }
    Ok(normalized)
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
