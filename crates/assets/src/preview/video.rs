//! Bounded CPU movie inspection using the pinned core codecs.
//!
//! The owner retains only a container index, codec reference pictures and one
//! decoded output batch. Returned batches belong to the caller and must be
//! released or bounded independently. No video or soundtrack is predecoded.
//! Codec calls are atomic cancellation units. Native AV1/Opus workspace sizes
//! are estimates because core exposes no allocator hook or interrupt callback.
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use vera20k_core::assets::{
    av1_decode::Av1Decoder,
    bink_audio::BinkAudioDecoder,
    bink_decode::{BinkDecoder, BinkFrame, ColorRange},
    bink_file::{BinkFile, BinkHeader},
    webm_file::{OPUS_SAMPLE_RATE, OpusPacketDecoder, WebmMovie},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoFormat {
    Bink,
    Webm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoAudioMode {
    Emit,
    /// Decode to preserve overlap/pre-skip state, then drop the samples.
    Discard,
}

#[derive(Clone, Copy, Debug)]
pub struct VideoLimits {
    pub max_input_bytes: usize,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: usize,
    pub max_frames: usize,
    pub max_tracks: usize,
    pub max_audio_tracks: usize,
    pub max_blocks: usize,
    pub max_elements: usize,
    pub max_packet_bytes: usize,
    /// F32 interleaved bytes, including samples discarded during seeking.
    pub max_packet_pcm_bytes: usize,
    pub max_step_pcm_bytes: usize,
    /// Combined audio and video decoder calls in one step.
    pub max_step_packets: usize,
    pub max_working_bytes: usize,
    /// Explicit reservation for native AV1 internals. This is an estimate.
    pub av1_workspace_bytes: usize,
}

impl Default for VideoLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 128 * 1024 * 1024,
            max_width: 1920,
            max_height: 1080,
            max_pixels: 1920 * 1080,
            max_frames: 100_000,
            max_tracks: 32,
            max_audio_tracks: 8,
            max_blocks: 300_000,
            max_elements: 2_000_000,
            max_packet_bytes: 8 * 1024 * 1024,
            max_packet_pcm_bytes: 4 * 1024 * 1024,
            max_step_pcm_bytes: 8 * 1024 * 1024,
            max_step_packets: 16,
            max_working_bytes: 256 * 1024 * 1024,
            av1_workspace_bytes: 64 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VideoAudioInfo {
    pub track_index: usize,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Clone, Debug)]
pub struct VideoInfo {
    pub format: VideoFormat,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub frame_count: usize,
    pub audio_tracks: Vec<VideoAudioInfo>,
    pub input_bytes: usize,
    /// Logical reservation including input, parse peak, codec and one batch.
    pub reserved_working_bytes: usize,
    pub codec_workspace_is_estimated: bool,
    pub warnings: Vec<String>,
}

impl VideoInfo {
    /// Rational video clock, rounded down. `frame_count` is the end boundary.
    pub fn frame_time_ns(&self, frame: usize) -> Result<u64> {
        ensure!(frame <= self.frame_count, "video clock frame out of range");
        let time =
            frame as u128 * u128::from(self.fps_den) * 1_000_000_000 / u128::from(self.fps_num);
        u64::try_from(time).context("video clock overflow")
    }

    pub fn frame_at_ns(&self, time_ns: u64) -> usize {
        let frame = u128::from(time_ns) * u128::from(self.fps_num)
            / (u128::from(self.fps_den) * 1_000_000_000);
        frame.min(self.frame_count.saturating_sub(1) as u128) as usize
    }
}

#[derive(Debug)]
pub struct VideoFrame {
    pub index: usize,
    pub pts_ns: u64,
    /// Opaque packed RGBA8 in top-to-bottom order, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub struct VideoPcmChunk {
    pub track_index: usize,
    /// Bink frame index or WebM audio packet index.
    pub packet_index: usize,
    pub sample_rate: u32,
    pub channels: u16,
    pub start_sample_frame: u64,
    /// Contiguous decoded sample clock after core Opus pre-skip, rounded down.
    /// Container timestamp gaps and discard-padding are not reconstructed.
    pub pts_ns: u64,
    /// Core WebM scaled block timestamp, independent of the PCM clock.
    pub source_time_ns: Option<i64>,
    pub samples: Vec<f32>,
}

#[derive(Debug)]
pub struct VideoStep {
    /// A changed generation requires the caller to clear queued audio/pictures.
    pub generation: u64,
    pub reset: bool,
    pub target_frame: usize,
    pub next_frame: usize,
    pub reached_target: bool,
    pub packets_decoded: usize,
    /// Only the requested target is converted. Seek progress has no picture.
    pub frame: Option<VideoFrame>,
    pub audio: Vec<VideoPcmChunk>,
}

struct BinkTrack {
    decoder: BinkAudioDecoder,
    sample_frames: u64,
}

struct WebmAudio {
    decoder: OpusPacketDecoder,
    packet: usize,
    sample_frames: u64,
}

enum Codec {
    Bink {
        file: BinkFile,
        decoder: Box<BinkDecoder>,
        audio: Vec<BinkTrack>,
        audio_cursor: usize,
    },
    Webm {
        movie: WebmMovie,
        decoder: Box<Av1Decoder>,
        audio: Option<Box<WebmAudio>>,
    },
}

pub struct VideoSession {
    info: VideoInfo,
    limits: VideoLimits,
    codec: Codec,
    next_frame: usize,
    partial_audio: bool,
    generation: u64,
    needs_reset: bool,
    reset_notice: bool,
}

fn check_cancel(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), "video operation cancelled");
    Ok(())
}

fn sum(values: &[usize]) -> Result<usize> {
    values.iter().try_fold(0usize, |total, value| {
        total.checked_add(*value).context("video budget overflow")
    })
}

fn product(left: usize, right: usize) -> Result<usize> {
    left.checked_mul(right).context("video budget overflow")
}

fn dimensions(width: u32, height: u32, limits: &VideoLimits) -> Result<usize> {
    ensure!(width > 0 && height > 0, "zero video dimensions");
    ensure!(
        width <= limits.max_width && height <= limits.max_height,
        "video dimension limit"
    );
    let pixels = product(width as usize, height as usize)?;
    ensure!(pixels <= limits.max_pixels, "video pixel limit");
    Ok(pixels)
}

fn batch_reserve(limits: &VideoLimits) -> Result<usize> {
    // Bink Vec growth, current packet plus retained batch and chunk Vec growth.
    sum(&[
        product(limits.max_packet_pcm_bytes, 2)?,
        limits.max_step_pcm_bytes,
        product(
            limits.max_step_packets,
            4 * std::mem::size_of::<VideoPcmChunk>(),
        )?,
        limits.max_packet_bytes,
    ])
}

impl VideoSession {
    pub fn open(
        bytes: Arc<[u8]>,
        format: VideoFormat,
        limits: VideoLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        check_cancel(cancelled)?;
        ensure!(
            bytes.len() <= limits.max_input_bytes,
            "video input byte limit"
        );
        ensure!(
            limits.max_step_packets > 0,
            "video step packet limit must be positive"
        );
        ensure!(
            limits.max_packet_pcm_bytes > 0
                && limits.max_packet_pcm_bytes <= limits.max_step_pcm_bytes,
            "video PCM limits cannot make progress"
        );
        let input_bytes = bytes.len();
        let (codec, mut info) = match format {
            VideoFormat::Bink => open_bink(bytes, &limits, cancelled)?,
            VideoFormat::Webm => open_webm(bytes, &limits, cancelled)?,
        };
        info.input_bytes = input_bytes;
        // Validate the complete video clock before publishing a session.
        info.frame_time_ns(info.frame_count)?;
        check_cancel(cancelled)?;
        Ok(Self {
            info,
            limits,
            codec,
            next_frame: 0,
            partial_audio: false,
            generation: 0,
            needs_reset: false,
            reset_notice: false,
        })
    }

    pub fn info(&self) -> &VideoInfo {
        &self.info
    }
    pub fn next_frame(&self) -> usize {
        self.next_frame
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Reset is performed at the next step, which publishes the new generation.
    pub fn rewind(&mut self) {
        self.needs_reset = true;
    }

    /// Each call decodes at most `max_step_packets` packets and charges at most
    /// `max_step_pcm_bytes` of PCM work. Continue with the same target until
    /// `reached_target`. A completed target is a no-op, without duplicate audio.
    /// Backward seeks and failed/cancelled calls flush and replay from zero.
    /// Emit for playback and timed seeks: PCM in an earlier video slot may
    /// overlap the seek time and must be trimmed by its sample clock. Discard
    /// irreversibly drops those samples; changing modes does not replay them.
    /// Final WebM video waits for bounded audio-tail drain.
    pub fn step(
        &mut self,
        target_frame: usize,
        audio_mode: VideoAudioMode,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<VideoStep> {
        ensure!(
            target_frame < self.info.frame_count,
            "video target frame out of range"
        );
        let result = self.step_inner(target_frame, audio_mode, cancelled);
        if result.is_err() {
            self.needs_reset = true;
        }
        result
    }

    fn reset(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        self.generation = self
            .generation
            .checked_add(1)
            .context("video generation overflow")?;
        match &mut self.codec {
            Codec::Bink {
                decoder,
                audio,
                audio_cursor,
                ..
            } => {
                decoder.flush();
                for track in audio {
                    check_cancel(cancelled)?;
                    track.decoder.reset();
                    track.sample_frames = 0;
                }
                *audio_cursor = 0;
            }
            Codec::Webm {
                movie,
                decoder,
                audio,
            } => {
                decoder.flush();
                *audio = None;
                if let Some(track) = &movie.audio {
                    *audio = Some(Box::new(WebmAudio {
                        decoder: OpusPacketDecoder::new(track)?,
                        packet: 0,
                        sample_frames: 0,
                    }));
                }
            }
        }
        self.next_frame = 0;
        self.partial_audio = false;
        self.needs_reset = false;
        self.reset_notice = true;
        Ok(())
    }

    fn step_inner(
        &mut self,
        target: usize,
        mode: VideoAudioMode,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<VideoStep> {
        check_cancel(cancelled)?;
        if self.needs_reset
            || self.next_frame > target + 1
            || (self.next_frame > target && self.partial_audio)
        {
            self.reset(cancelled)?;
        }
        let mut audio = Vec::new();
        let mut packets = 0;
        let mut pcm_work = 0;
        let mut advanced = false;
        while self.next_frame <= target && packets < self.limits.max_step_packets {
            check_cancel(cancelled)?;
            let end_ns = self.info.frame_time_ns(self.next_frame + 1)?;
            let last = self.next_frame + 1 == self.info.frame_count;
            match self.codec.audio_step(
                self.next_frame,
                end_ns,
                last,
                self.limits.max_step_pcm_bytes - pcm_work,
                &self.limits,
                cancelled,
            )? {
                AudioStep::Wait => break,
                AudioStep::Decoded(chunk, cost) => {
                    self.partial_audio = true;
                    packets += 1;
                    pcm_work += cost;
                    if mode == VideoAudioMode::Emit {
                        audio.push(chunk);
                    }
                    continue;
                }
                AudioStep::Done => {}
            }
            self.codec
                .decode_video(self.next_frame, self.limits.max_packet_bytes)?;
            check_cancel(cancelled)?;
            self.next_frame += 1;
            self.partial_audio = false;
            self.codec.finish_slot();
            packets += 1;
            advanced = true;
        }
        let reached_target = self.next_frame == target + 1;
        let frame = if reached_target && advanced {
            Some(VideoFrame {
                index: target,
                pts_ns: self.info.frame_time_ns(target)?,
                rgba: self.codec.rgba(cancelled)?,
            })
        } else {
            None
        };
        check_cancel(cancelled)?;
        Ok(VideoStep {
            generation: self.generation,
            reset: std::mem::take(&mut self.reset_notice),
            target_frame: target,
            next_frame: self.next_frame,
            reached_target,
            packets_decoded: packets,
            frame,
            audio,
        })
    }
}

enum AudioStep {
    Done,
    Wait,
    Decoded(VideoPcmChunk, usize),
}

#[allow(clippy::too_many_arguments)]
fn pcm_chunk(
    track_index: usize,
    packet_index: usize,
    rate: u32,
    channels: u16,
    cursor: &mut u64,
    source_time_ns: Option<i64>,
    samples: Vec<f32>,
) -> Result<VideoPcmChunk> {
    ensure!(
        samples.len().is_multiple_of(usize::from(channels)),
        "incomplete decoded PCM frame"
    );
    let start_sample_frame = *cursor;
    let pts_ns = u64::try_from(u128::from(*cursor) * 1_000_000_000 / u128::from(rate))
        .context("PCM clock overflow")?;
    *cursor = cursor
        .checked_add((samples.len() / usize::from(channels)) as u64)
        .context("PCM sample clock overflow")?;
    Ok(VideoPcmChunk {
        track_index,
        packet_index,
        sample_rate: rate,
        channels,
        start_sample_frame,
        pts_ns,
        source_time_ns,
        samples,
    })
}

impl Codec {
    #[allow(clippy::too_many_arguments)]
    fn audio_step(
        &mut self,
        frame: usize,
        end_ns: u64,
        last: bool,
        remaining: usize,
        limits: &VideoLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<AudioStep> {
        check_cancel(cancelled)?;
        match self {
            Self::Bink {
                file,
                audio,
                audio_cursor,
                ..
            } => {
                let packets = file.audio_packets(frame)?;
                let Some(packet) = packets.get(*audio_cursor) else {
                    return Ok(AudioStep::Done);
                };
                ensure!(
                    packet.bytes.len() <= limits.max_packet_bytes,
                    "audio packet byte limit"
                );
                let track = audio
                    .get_mut(packet.track_index)
                    .context("Bink audio track out of range")?;
                let cost = bink_pcm_cost(packet.bytes, track.decoder.channels(), limits)?;
                if cost > remaining {
                    return Ok(AudioStep::Wait);
                }
                let samples = track.decoder.decode_packet(packet.bytes)?;
                check_cancel(cancelled)?;
                ensure!(
                    product(samples.len(), 4)? <= cost,
                    "Bink PCM exceeded declared size"
                );
                let chunk = pcm_chunk(
                    packet.track_index,
                    frame,
                    track.decoder.sample_rate(),
                    track.decoder.channels(),
                    &mut track.sample_frames,
                    None,
                    samples,
                )?;
                *audio_cursor += 1;
                Ok(AudioStep::Decoded(chunk, cost))
            }
            Self::Webm { movie, audio, .. } => {
                let (Some(track), Some(state)) = (&movie.audio, audio.as_mut()) else {
                    return Ok(AudioStep::Done);
                };
                if state.packet >= track.packet_count() {
                    return Ok(AudioStep::Done);
                }
                let source_time = track
                    .packet_time_ns(state.packet)
                    .context("missing Opus timestamp")?;
                if !last && i128::from(source_time) >= i128::from(end_ns) {
                    return Ok(AudioStep::Done);
                }
                // Core accepts up to 120 ms per Opus packet at 48 kHz.
                let cost = product(5760 * usize::from(track.channels), 4)?;
                ensure!(cost <= limits.max_packet_pcm_bytes, "Opus packet PCM limit");
                if cost > remaining {
                    return Ok(AudioStep::Wait);
                }
                let samples = state.decoder.decode(movie, state.packet)?;
                check_cancel(cancelled)?;
                ensure!(
                    product(samples.len(), 4)? <= cost,
                    "Opus PCM exceeded packet limit"
                );
                let chunk = pcm_chunk(
                    0,
                    state.packet,
                    OPUS_SAMPLE_RATE,
                    track.channels,
                    &mut state.sample_frames,
                    Some(source_time),
                    samples,
                )?;
                state.packet += 1;
                Ok(AudioStep::Decoded(chunk, cost))
            }
        }
    }

    fn decode_video(&mut self, frame: usize, limit: usize) -> Result<()> {
        match self {
            Self::Bink { file, decoder, .. } => {
                let packet = file.video_packet(frame)?;
                ensure!(packet.len() <= limit, "video packet byte limit");
                decoder.decode_frame(packet)?;
            }
            Self::Webm { movie, decoder, .. } => {
                let packet = movie.video_packet(frame)?;
                ensure!(packet.len() <= limit, "video packet byte limit");
                decoder.decode_frame(packet)?;
            }
        }
        Ok(())
    }

    fn finish_slot(&mut self) {
        if let Self::Bink { audio_cursor, .. } = self {
            *audio_cursor = 0;
        }
    }

    fn rgba(&self, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>> {
        match self {
            Self::Bink { decoder, .. } => frame_rgba(&decoder.cur, cancelled),
            Self::Webm { decoder, .. } => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    frame_rgba(&decoder.cur, cancelled)
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = (decoder, cancelled);
                    anyhow::bail!("CPU AV1 unavailable on wasm32")
                }
            }
        }
    }
}

fn bink_pcm_cost(packet: &[u8], channels: u16, limits: &VideoLimits) -> Result<usize> {
    let field: [u8; 4] = packet
        .get(..4)
        .context("truncated Bink PCM declaration")?
        .try_into()
        .context("Bink PCM declaration")?;
    let declared = u32::from_le_bytes(field) as usize;
    ensure!(
        declared.is_multiple_of(2 * usize::from(channels)),
        "incomplete Bink PCM frame"
    );
    let cost = product(declared, 2)?;
    ensure!(cost <= limits.max_packet_pcm_bytes, "Bink packet PCM limit");
    Ok(cost)
}

fn open_bink(
    bytes: Arc<[u8]>,
    limits: &VideoLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Codec, VideoInfo)> {
    // Probe is allocation-free. Bound counts before core builds descriptor/index Vecs.
    let header = BinkHeader::probe(&bytes)?;
    let pixels = dimensions(header.width, header.height, limits)?;
    let frames = header.num_frames as usize;
    let tracks = header.num_audio_tracks as usize;
    ensure!(
        frames > 0 && frames <= limits.max_frames,
        "video frame count limit"
    );
    ensure!(
        tracks <= limits.max_audio_tracks && tracks <= limits.max_tracks,
        "video audio track limit"
    );
    ensure!(!header.has_alpha(), "core CPU Bink alpha is unsupported");
    ensure!(!header.is_gray(), "core CPU grayscale Bink is unsupported");
    let w = header.width as usize;
    let h = header.height as usize;
    let align = |value: usize, block: usize| -> Result<usize> {
        Ok(value
            .checked_add(block - 1)
            .context("video alignment overflow")?
            / block
            * block)
    };
    let planes = sum(&[
        product(align(w, 16)?, align(h, 16)?)?,
        product(product(align(w, 32)? / 2, align(h, 32)? / 2)?, 2)?,
    ])?;
    let bundles = product(product(w.div_ceil(8), h.div_ceil(8))?, 64 * 9)?;
    let working = sum(&[
        bytes.len(),
        product(frames + 1, 32)?,
        product(tracks, 512 * 1024)?,
        product(planes, 2)?,
        bundles,
        512 * 1024,
        product(pixels, 4)?,
        batch_reserve(limits)?,
    ])?;
    ensure!(
        working <= limits.max_working_bytes,
        "video working byte limit"
    );
    check_cancel(cancelled)?;
    let file = BinkFile::parse(bytes)?;
    check_cancel(cancelled)?;
    for entry in &file.frame_index {
        check_cancel(cancelled)?;
        ensure!(
            entry.size as usize <= limits.max_packet_bytes,
            "Bink frame packet byte limit"
        );
    }
    let mut audio = Vec::new();
    let mut audio_tracks = Vec::new();
    for (track_index, track) in file.header.audio_tracks.iter().enumerate() {
        check_cancel(cancelled)?;
        let decoder = BinkAudioDecoder::new(*track)?;
        audio_tracks.push(VideoAudioInfo {
            track_index,
            sample_rate: decoder.sample_rate(),
            channels: decoder.channels(),
        });
        audio.push(BinkTrack {
            decoder,
            sample_frames: 0,
        });
    }
    let info = VideoInfo {
        format: VideoFormat::Bink,
        width: header.width,
        height: header.height,
        fps_num: header.fps_num,
        fps_den: header.fps_den,
        frame_count: frames,
        audio_tracks,
        input_bytes: 0,
        reserved_working_bytes: working,
        codec_workspace_is_estimated: false,
        warnings: Vec::new(),
    };
    let decoder = Box::new(BinkDecoder::new(&file.header)?);
    check_cancel(cancelled)?;
    Ok((
        Codec::Bink {
            file,
            decoder,
            audio,
            audio_cursor: 0,
        },
        info,
    ))
}

fn open_webm(
    bytes: Arc<[u8]>,
    limits: &VideoLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Codec, VideoInfo)> {
    let scan = WebmScan::run(&bytes, limits, cancelled)?;
    let (width, height) = scan.video.context("no AV1 video track")?;
    let pixels = dimensions(width, height, limits)?;
    // RawBlock + final audio/video ranges, including Vec growth/reallocation.
    // Tracks include heap CodecID bytes, counted even for replaced fields.
    let container = sum(&[
        product(scan.blocks, 4 * (32 + 24 + 16))?,
        product(scan.tracks, 4 * 128)?,
        product(scan.codec_bytes, 3)?,
    ])?;
    let working = sum(&[
        bytes.len(),
        container,
        limits.av1_workspace_bytes,
        product(pixels, 8)?,
        2 * 1024 * 1024,
        batch_reserve(limits)?,
    ])?;
    ensure!(
        limits.av1_workspace_bytes > 0,
        "AV1 workspace reservation must be positive"
    );
    ensure!(
        working <= limits.max_working_bytes,
        "video working byte limit"
    );
    check_cancel(cancelled)?;
    let movie = WebmMovie::parse(bytes)?;
    check_cancel(cancelled)?;
    ensure!(
        movie.width == width && movie.height == height,
        "WebM preflight dimensions disagree with core"
    );
    ensure!(
        movie.frame_count() <= limits.max_frames,
        "video frame count limit"
    );
    let mut audio_tracks = Vec::new();
    let audio = if let Some(track) = &movie.audio {
        let cost = product(5760 * usize::from(track.channels), 4)?;
        ensure!(cost <= limits.max_packet_pcm_bytes, "Opus packet PCM limit");
        check_cancel(cancelled)?;
        audio_tracks.push(VideoAudioInfo {
            track_index: 0,
            sample_rate: OPUS_SAMPLE_RATE,
            channels: track.channels,
        });
        Some(Box::new(WebmAudio {
            decoder: OpusPacketDecoder::new(track)?,
            packet: 0,
            sample_frames: 0,
        }))
    } else {
        None
    };
    let mut warnings = vec!["AV1/Opus working reservation is estimated; core has no allocator cap or in-packet cancellation".into(),
        "Video uses the core constant frame clock; Opus chunks use contiguous post-pre-skip samples and expose source timestamps separately".into()];
    if scan.opus && movie.audio.is_none() {
        warnings.push("Core ignored an invalid/unsupported Opus track header".into());
    }
    let info = VideoInfo {
        format: VideoFormat::Webm,
        width,
        height,
        fps_num: movie.fps_num,
        fps_den: movie.fps_den,
        frame_count: movie.frame_count(),
        audio_tracks,
        input_bytes: 0,
        reserved_working_bytes: working,
        codec_workspace_is_estimated: true,
        warnings,
    };
    let decoder = Box::new(Av1Decoder::new(width, height)?);
    check_cancel(cancelled)?;
    Ok((
        Codec::Webm {
            movie,
            decoder,
            audio,
        },
        info,
    ))
}

fn plane_fits(length: usize, stride: usize, width: usize, height: usize) -> Result<()> {
    ensure!(stride >= width, "YUV stride shorter than visible row");
    let end = sum(&[product(height.saturating_sub(1), stride)?, width])?;
    ensure!(length >= end, "YUV plane shorter than visible image");
    Ok(())
}

fn frame_rgba(frame: &BinkFrame, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    check_cancel(cancelled)?;
    let w = frame.width as usize;
    let h = frame.height as usize;
    ensure!(w > 0 && h > 0, "zero YUV dimensions");
    plane_fits(frame.y.len(), frame.stride_y, w, h)?;
    plane_fits(frame.u.len(), frame.stride_uv, w.div_ceil(2), h.div_ceil(2))?;
    plane_fits(frame.v.len(), frame.stride_uv, w.div_ceil(2), h.div_ceil(2))?;
    let mut rgba = vec![0; product(product(w, h)?, 4)?];
    for row in 0..h {
        check_cancel(cancelled)?;
        for col in 0..w {
            let y = i32::from(frame.y[row * frame.stride_y + col]);
            let uv = row / 2 * frame.stride_uv + col / 2;
            let d = i32::from(frame.u[uv]) - 128;
            let e = i32::from(frame.v[uv]) - 128;
            // vera20k src/render/bink_movie.rs CPU upload conversion.
            let (r, g, b) = match frame.color_range {
                ColorRange::Mpeg => {
                    let c = (y - 16) * 298;
                    (
                        (c + 409 * e + 128) >> 8,
                        (c - 100 * d - 208 * e + 128) >> 8,
                        (c + 516 * d + 128) >> 8,
                    )
                }
                ColorRange::Jpeg => (
                    y + ((359 * e + 128) >> 8),
                    y + ((-88 * d - 183 * e + 128) >> 8),
                    y + ((454 * d + 128) >> 8),
                ),
            };
            let at = (row * w + col) * 4;
            rgba[at..at + 4].copy_from_slice(&[
                r.clamp(0, 255) as u8,
                g.clamp(0, 255) as u8,
                b.clamp(0, 255) as u8,
                255,
            ]);
        }
    }
    check_cancel(cancelled)?;
    Ok(rgba)
}

// Allocation-free admission guard. Core remains the semantic container parser.
// Only contexts traversed by core are visited, with fixed nesting depth.
const SEGMENT: u32 = 0x1853_8067;
const TRACKS: u32 = 0x1654_AE6B;
const CLUSTER: u32 = 0x1F43_B675;
const SEGMENT_CHILDREN: [u32; 7] = [
    CLUSTER,
    0x114D_9B74,
    0x1549_A966,
    TRACKS,
    0x1C53_BB6B,
    0x1254_C367,
    0x1043_A770,
];

struct Element {
    id: u32,
    start: usize,
    end: Option<usize>,
}

fn vint(bytes: &[u8], at: usize, max_len: usize) -> Result<(u64, usize, bool)> {
    let first = *bytes.get(at).context("truncated EBML integer")?;
    let len = first.leading_zeros() as usize + 1;
    ensure!(len <= max_len, "invalid EBML integer length");
    let end = at.checked_add(len).context("EBML offset overflow")?;
    let field = bytes.get(at..end).context("truncated EBML integer")?;
    let mut value = u64::from(first) & (0xff >> len);
    for byte in &field[1..] {
        value = (value << 8) | u64::from(*byte);
    }
    Ok((value, len, value == (1u64 << (7 * len)) - 1))
}

fn scalar(bytes: &[u8]) -> Result<u64> {
    ensure!(bytes.len() <= 8, "oversized EBML scalar");
    Ok(bytes
        .iter()
        .fold(0, |value, byte| (value << 8) | u64::from(*byte)))
}

#[derive(Default)]
struct WebmScan {
    elements: usize,
    blocks: usize,
    tracks: usize,
    audio_tracks: usize,
    codec_bytes: usize,
    video: Option<(u32, u32)>,
    opus: bool,
}

impl WebmScan {
    fn run(bytes: &[u8], limits: &VideoLimits, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        let mut scan = Self::default();
        let mut at = 0;
        while at < bytes.len() {
            let item = scan.element(bytes, at, bytes.len(), limits, cancelled)?;
            let end = item.end.unwrap_or(bytes.len());
            if item.id == SEGMENT {
                scan.segment(bytes, item.start, end, limits, cancelled)?;
            }
            at = end;
        }
        Ok(scan)
    }

    fn element(
        &mut self,
        bytes: &[u8],
        at: usize,
        limit: usize,
        limits: &VideoLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Element> {
        check_cancel(cancelled)?;
        self.elements = self
            .elements
            .checked_add(1)
            .context("EBML count overflow")?;
        ensure!(self.elements <= limits.max_elements, "WebM element limit");
        let scoped = bytes.get(..limit).context("EBML parent outside input")?;
        let (id, id_len, _) = vint(scoped, at, 4)?;
        let (size, size_len, unknown) = vint(scoped, at + id_len, 8)?;
        let start = at + id_len + size_len;
        let end = if unknown {
            None
        } else {
            let size = usize::try_from(size).context("EBML size overflow")?;
            let end = start.checked_add(size).context("EBML size overflow")?;
            ensure!(end <= limit, "EBML element exceeds parent");
            Some(end)
        };
        Ok(Element {
            id: (id | 1 << (7 * id_len)) as u32,
            start,
            end,
        })
    }

    fn finite(item: &Element) -> Result<usize> {
        item.end.context("unsupported unknown-size WebM child")
    }

    fn segment(
        &mut self,
        bytes: &[u8],
        mut at: usize,
        end: usize,
        limits: &VideoLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        while at < end {
            let item = self.element(bytes, at, end, limits, cancelled)?;
            if item.id == CLUSTER {
                at = self.cluster(bytes, item.start, item.end, end, limits, cancelled)?;
                continue;
            }
            let child_end = Self::finite(&item)?;
            match item.id {
                TRACKS => {
                    let mut entry = item.start;
                    while entry < child_end {
                        let track = self.element(bytes, entry, child_end, limits, cancelled)?;
                        let track_end = Self::finite(&track)?;
                        if track.id == 0xae {
                            self.track(bytes, track.start, track_end, limits, cancelled)?;
                        }
                        entry = track_end;
                    }
                }
                0x1549_A966 => {
                    let mut entry = item.start;
                    while entry < child_end {
                        let field = self.element(bytes, entry, child_end, limits, cancelled)?;
                        entry = Self::finite(&field)?;
                    }
                }
                _ => {}
            }
            at = child_end;
        }
        Ok(())
    }

    fn track(
        &mut self,
        bytes: &[u8],
        mut at: usize,
        end: usize,
        limits: &VideoLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        self.tracks += 1;
        ensure!(self.tracks <= limits.max_tracks, "WebM track limit");
        let mut kind = 0;
        let mut codec: &[u8] = &[];
        let mut width = 0;
        let mut height = 0;
        while at < end {
            let field = self.element(bytes, at, end, limits, cancelled)?;
            let field_end = Self::finite(&field)?;
            let body = &bytes[field.start..field_end];
            match field.id {
                0x83 => kind = scalar(body)?,
                0x86 => {
                    self.codec_bytes = self
                        .codec_bytes
                        .checked_add(body.len())
                        .context("WebM CodecID byte count overflow")?;
                    codec = body;
                }
                0xe0 => {
                    let mut pos = field.start;
                    while pos < field_end {
                        let dimension = self.element(bytes, pos, field_end, limits, cancelled)?;
                        let dim_end = Self::finite(&dimension)?;
                        match dimension.id {
                            0xb0 => width = scalar(&bytes[dimension.start..dim_end])?,
                            0xba => height = scalar(&bytes[dimension.start..dim_end])?,
                            _ => {}
                        }
                        pos = dim_end;
                    }
                }
                _ => {}
            }
            at = field_end;
        }
        if kind == 2 {
            self.audio_tracks += 1;
            ensure!(
                self.audio_tracks <= limits.max_audio_tracks,
                "WebM audio track limit"
            );
            self.opus |= codec == b"A_OPUS";
        }
        if kind == 1 && codec == b"V_AV1" && self.video.is_none() {
            let width = u32::try_from(width).context("WebM width overflow")?;
            let height = u32::try_from(height).context("WebM height overflow")?;
            dimensions(width, height, limits)?;
            self.video = Some((width, height));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn cluster(
        &mut self,
        bytes: &[u8],
        mut at: usize,
        end: Option<usize>,
        parent_end: usize,
        limits: &VideoLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<usize> {
        let limit = end.unwrap_or(parent_end);
        while at < limit {
            let item = self.element(bytes, at, limit, limits, cancelled)?;
            if end.is_none() && SEGMENT_CHILDREN.contains(&item.id) {
                return Ok(at);
            }
            let child_end = Self::finite(&item)?;
            match item.id {
                0xa3 => self.block(bytes, item.start, child_end, limits)?,
                0xa0 => {
                    let mut pos = item.start;
                    while pos < child_end {
                        let block = self.element(bytes, pos, child_end, limits, cancelled)?;
                        let block_end = Self::finite(&block)?;
                        if block.id == 0xa1 {
                            self.block(bytes, block.start, block_end, limits)?;
                        }
                        pos = block_end;
                    }
                }
                _ => {}
            }
            at = child_end;
        }
        Ok(limit)
    }

    fn block(
        &mut self,
        bytes: &[u8],
        start: usize,
        end: usize,
        limits: &VideoLimits,
    ) -> Result<()> {
        self.blocks += 1;
        ensure!(self.blocks <= limits.max_blocks, "WebM block limit");
        let (_, track_len, _) = vint(&bytes[..end], start, 8)?;
        let payload = start
            .checked_add(track_len + 3)
            .context("WebM block offset overflow")?;
        ensure!(payload <= end, "truncated WebM block");
        ensure!(
            bytes[payload - 1] & 6 == 0,
            "core does not support laced WebM blocks"
        );
        ensure!(
            end - payload <= limits.max_packet_bytes,
            "WebM packet byte limit"
        );
        Ok(())
    }
}

#[cfg(test)]
#[path = "video_tests.rs"]
mod tests;
