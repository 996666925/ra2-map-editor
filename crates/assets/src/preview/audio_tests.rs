use super::*;
use std::cell::Cell;
use vera20k_core::assets::{audio_bag::decode_bag_audio, ima_adpcm, opus_file};

fn wav(tag: u16, bits: u16, channels: u16, align: u16, data: &[u8]) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&tag.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&22_050u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&align.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(data);
    if !data.len().is_multiple_of(2) {
        bytes.push(0);
    }
    let riff_size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    bytes
}

fn decode_file(bytes: &[u8], format: AudioFormat) -> AudioClip {
    decode(
        bytes,
        &AudioSelection::File(format),
        AudioLimits::default(),
        &|| false,
    )
    .unwrap()
}

fn assert_pcm(clip: &AudioClip, expected: &[i16]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|&sample| f32::from(sample) / 32768.0)
        .collect();
    assert_eq!(clip.samples.as_ref(), expected);
    assert_eq!(
        clip.metadata.decoded_frames,
        expected.len() as u64 / u64::from(clip.channels)
    );
    assert_eq!(
        clip.metadata.duration_seconds,
        clip.metadata.decoded_frames as f64 / f64::from(clip.sample_rate)
    );
}

fn error(bytes: &[u8], selection: AudioSelection, limits: AudioLimits, text: &str) {
    let actual = decode(bytes, &selection, limits, &|| false)
        .unwrap_err()
        .to_string();
    assert!(actual.contains(text), "expected {text:?}, got {actual:?}");
}

#[test]
fn wav_pcm8_and_pcm16_preserve_rate_channels_and_sample_scale() {
    let clip = decode_file(&wav(1, 8, 1, 1, &[0, 128, 255]), AudioFormat::Wav);
    assert_eq!(clip.metadata.codec, AudioCodec::Pcm8);
    assert_eq!((clip.sample_rate, clip.channels), (22_050, 1));
    assert_pcm(&clip, &[i16::MIN, 0, 32512]);
    let raw: Vec<_> = [i16::MIN, i16::MAX, -1, 0]
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect();
    let clip = decode_file(&wav(1, 16, 2, 4, &raw), AudioFormat::Wav);
    assert_eq!(clip.metadata.codec, AudioCodec::Pcm16);
    assert_eq!(clip.channels, 2);
    assert_pcm(&clip, &[i16::MIN, i16::MAX, -1, 0]);
    let shared = clip.clone();
    assert!(Arc::ptr_eq(&clip.samples, &shared.samples));
}

#[test]
fn wav_rejects_truncated_samples_frames_data_and_unsupported_formats() {
    let limits = AudioLimits::default();
    let selection = || AudioSelection::File(AudioFormat::Wav);
    error(
        &wav(1, 16, 1, 2, &[0]),
        selection(),
        limits,
        "truncated PCM sample",
    );
    error(
        &wav(1, 8, 2, 2, &[0]),
        selection(),
        limits,
        "incomplete interleaved frame",
    );
    error(
        &wav(3, 32, 1, 4, &[0; 4]),
        selection(),
        limits,
        "unsupported WAV format",
    );
    error(
        &wav(1, 24, 1, 3, &[0; 3]),
        selection(),
        limits,
        "unsupported PCM bit depth",
    );
    error(
        &wav(1, 8, 3, 3, &[0; 3]),
        selection(),
        limits,
        "channel count",
    );
    error(
        &wav(1, 16, 1, 1, &[0; 2]),
        selection(),
        limits,
        "block alignment",
    );
    error(
        &wav(1, 8, 1, 1, &[]),
        selection(),
        limits,
        "no playable samples",
    );
    let mut truncated = wav(1, 16, 1, 2, &[0; 4]);
    truncated.pop();
    error(&truncated, selection(), limits, "truncated WAV data");
    let mut zero_rate = wav(1, 8, 1, 1, &[128]);
    zero_rate[24..28].fill(0);
    error(&zero_rate, selection(), limits, "sample rate is zero");
}

#[test]
fn wav_input_pcm_f32_and_aggregate_budgets_are_independent() {
    let bytes = wav(1, 8, 1, 1, &[128; 8]);
    let default = AudioLimits::default();
    let selection = || AudioSelection::File(AudioFormat::Wav);
    error(
        &bytes,
        selection(),
        AudioLimits {
            max_input_bytes: bytes.len() - 1,
            ..default
        },
        "input exceeds",
    );
    error(
        &bytes,
        selection(),
        AudioLimits {
            max_pcm_bytes: 15,
            ..default
        },
        "PCM exceeds",
    );
    error(
        &bytes,
        selection(),
        AudioLimits {
            max_sample_bytes: 31,
            ..default
        },
        "f32 samples exceed",
    );
    let peak = bytes.len() + 8 * (2 + 4 + 4) + 2 * size_of::<usize>();
    error(
        &bytes,
        selection(),
        AudioLimits {
            max_working_bytes: peak - 1,
            ..default
        },
        "working byte budget",
    );
    let clip = decode(
        &bytes,
        &selection(),
        AudioLimits {
            max_pcm_bytes: 16,
            max_sample_bytes: 32,
            max_working_bytes: peak,
            ..default
        },
        &|| false,
    )
    .unwrap();
    assert_eq!(clip.samples.len(), 8);
    assert!(sample_budget(1, usize::MAX, 0, default).is_err());
}

#[test]
fn cancellation_interrupts_before_input_and_during_pcm_runs() {
    let selection = AudioSelection::File(AudioFormat::Wav);
    assert!(
        decode(&[], &selection, AudioLimits::default(), &|| true)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    let bytes = wav(1, 8, 1, 1, &[128; 32_768]);
    let calls = Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() >= 6
    };
    assert!(
        decode(&bytes, &selection, AudioLimits::default(), &cancelled)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    assert_eq!(calls.get(), 6);
}

fn mono_ima() -> Vec<u8> {
    vec![0xe8, 0x03, 10, 0, 0x11, 0x72, 0x84, 0x0f]
}

fn stereo_ima() -> Vec<u8> {
    vec![
        0xe8, 0x03, 10, 0, 0x18, 0xfc, 12, 0, 0x11, 0x72, 0x84, 0x0f, 0x88, 0x92, 0x34, 0x56,
    ]
}

#[test]
fn wav_ima_mono_stereo_and_stale_short_tail_match_core() {
    for (channels, stride, mut raw) in [(1, 8, mono_ima()), (2, 16, stereo_ima())] {
        // A short second block must use the previous block's stale payload.
        raw.extend_from_slice(&[0, 0, 0, 0]);
        let expected = ima_adpcm::decode_blocks(&raw, channels, stride);
        let clip = decode_file(
            &wav(0x11, 4, channels, stride as u16, &raw),
            AudioFormat::Wav,
        );
        assert_eq!(clip.metadata.codec, AudioCodec::ImaAdpcm);
        assert_pcm(&clip, &expected);
    }
}

#[test]
fn ima_first_short_block_uses_whole_real_groups_only() {
    let raw = &mono_ima()[..7];
    let clip = decode_file(&wav(0x11, 4, 1, 8, raw), AudioFormat::Wav);
    assert_pcm(&clip, &[1000]);
}

#[test]
fn ima_rejects_bad_state_alignment_and_late_corruption() {
    let limits = AudioLimits::default();
    let selection = || AudioSelection::File(AudioFormat::Wav);
    error(
        &wav(0x11, 4, 1, 0, &mono_ima()),
        selection(),
        limits,
        "block alignment",
    );
    error(
        &wav(0x11, 4, 1, 7, &[0; 7]),
        selection(),
        limits,
        "group alignment",
    );
    error(
        &wav(0x11, 4, 1, 8, &[0; 3]),
        selection(),
        limits,
        "predictor header",
    );
    for (at, value) in [(2, 89), (3, 1)] {
        let mut raw = mono_ima();
        let mut bad = mono_ima();
        bad[at] = value;
        raw.extend(bad);
        error(
            &wav(0x11, 4, 1, 8, &raw),
            selection(),
            limits,
            "predictor state",
        );
    }
}

#[test]
fn ima_budget_counts_stale_padded_final_block() {
    let mut raw = mono_ima();
    raw.push(0);
    // Two full 9-sample blocks, even though encoded length is only 9.
    let bytes = wav(0x11, 4, 1, 8, &raw);
    error(
        &bytes,
        AudioSelection::File(AudioFormat::Wav),
        AudioLimits {
            max_pcm_bytes: 35,
            ..AudioLimits::default()
        },
        "PCM exceeds",
    );
}

fn aud(format: u8, flags: u8, chunks: &[&[u8]]) -> Vec<u8> {
    let mut bytes = 22_050u16.to_le_bytes().to_vec();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    // Deliberately hostile reservation hint, which must never drive allocation.
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&[flags, format]);
    for &chunk in chunks {
        bytes.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
        // Core tolerates advisory output lengths (+2 in some retail AUDs).
        bytes.extend_from_slice(&(chunk.len() as u16 * 4 + 2).to_le_bytes());
        bytes.extend_from_slice(&0x0000_deafu32.to_le_bytes());
        bytes.extend_from_slice(chunk);
    }
    bytes
}

#[test]
fn aud99_preserves_ima_state_across_chunks_and_ignores_size_hints() {
    let bytes = aud(99, 2, &[&[0x77, 0x77], &[0x88, 0x1f]]);
    let expected = aud_file::decode_aud(&bytes).unwrap().1;
    let mut restarted = Vec::new();
    for chunk in [&[0x77, 0x77][..], &[0x88, 0x1f][..]] {
        decode_nibbles(chunk, &mut ImaAdpcmState::new(), &mut restarted);
    }
    assert_ne!(expected, restarted);
    let clip = decode_file(&bytes, AudioFormat::Aud);
    assert_eq!(clip.metadata.codec, AudioCodec::ImaAdpcm);
    assert_pcm(&clip, &expected);
    let stereo = decode_file(&aud(99, 3, &[&[0x77, 0x88]]), AudioFormat::Aud);
    assert_eq!(stereo.channels, 2);
    assert_eq!(stereo.metadata.decoded_frames, 2);
}

#[test]
fn aud_westwood_all_run_modes_and_chunk_reset_match_locked_core() {
    let chunks = [
        &[0x42, 128, 255, 0x82, 0x98, 0x76, 0xff, 0x03][..],
        &[0x02][..],
    ];
    let bytes = aud(1, 0, &chunks);
    let expected = aud_file::decode_aud(&bytes).unwrap().1;
    let clip = decode_file(&bytes, AudioFormat::Aud);
    assert_eq!(clip.metadata.codec, AudioCodec::Westwood);
    assert_pcm(&clip, &expected);
    assert_eq!(&clip.samples[clip.samples.len() - 2..], &[0.0, 0.0]);
}

#[test]
fn aud_westwood_expansion_is_preflighted_from_runs() {
    let bytes = aud(1, 0, &[&[63; 32]]);
    let sample_count = 63 * 32;
    error(
        &bytes,
        AudioSelection::File(AudioFormat::Aud),
        AudioLimits {
            max_pcm_bytes: sample_count * 2 - 1,
            ..AudioLimits::default()
        },
        "PCM exceeds",
    );
    let clip = decode_file(&bytes, AudioFormat::Aud);
    assert_eq!(clip.samples.len(), sample_count);
}

#[test]
fn aud_rejects_corrupt_chunks_and_unimplemented_codecs() {
    let selection = || AudioSelection::File(AudioFormat::Aud);
    let limits = AudioLimits::default();
    error(
        &aud(42, 2, &[&[0]]),
        selection(),
        limits,
        "unsupported AUD format",
    );
    error(
        &aud(1, 0, &[&[0x42, 128]]),
        selection(),
        limits,
        "truncated Westwood AUD run",
    );
    let mut bytes = aud(99, 2, &[&[0x77]]);
    bytes[16] = 0;
    error(&bytes, selection(), limits, "chunk magic");
    let mut bytes = aud(99, 2, &[&[0x77]]);
    bytes.pop();
    error(&bytes, selection(), limits, "chunk payload");
    let mut bytes = aud(99, 2, &[&[0x77]]);
    bytes.push(0);
    error(&bytes, selection(), limits, "chunk header");
}

fn bag_entry(flags: u32, stride: u32, size: usize) -> AudioBagEntry {
    AudioBagEntry {
        name: "VOICE".into(),
        offset: 900_000,
        size: size as u32,
        sample_rate: 22_050,
        flags,
        chunk_size: stride,
    }
}

#[test]
fn bag_exact_entry_pcm8_pcm16_and_ima_match_core() {
    for (entry, raw) in [
        (bag_entry(0, 0, 3), vec![0, 128, 255]),
        (bag_entry(5, 0, 8), vec![0, 128, 255, 127, 0, 0, 1, 0]),
        (bag_entry(12, 8, 8), mono_ima()),
        (bag_entry(13, 16, 16), stereo_ima()),
    ] {
        let expected = decode_bag_audio(&entry, &raw).unwrap();
        let clip = decode(
            &raw,
            &AudioSelection::BagEntry(entry.clone()),
            AudioLimits::default(),
            &|| false,
        )
        .unwrap();
        assert_eq!(clip.channels, entry.channels());
        assert_pcm(&clip, &expected.samples_i16);
    }
}

#[test]
fn bag_decode_rejects_container_bytes_zero_stride_and_partial_frames() {
    let limits = AudioLimits::default();
    error(
        &[128; 8],
        AudioSelection::BagEntry(bag_entry(0, 0, 2)),
        limits,
        "exact entry slice",
    );
    error(
        &mono_ima(),
        AudioSelection::BagEntry(bag_entry(12, 0, 8)),
        limits,
        "block alignment",
    );
    error(
        &[128; 3],
        AudioSelection::BagEntry(bag_entry(1, 0, 3)),
        limits,
        "interleaved frame",
    );
}

fn idx(first: u32, version: u32, stride: usize, entries: &[AudioBagEntry]) -> Vec<u8> {
    let mut bytes = first.to_le_bytes().to_vec();
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for entry in entries {
        let mut name = [0; 16];
        let len = entry.name.len().min(16);
        name[..len].copy_from_slice(&entry.name.as_bytes()[..len]);
        bytes.extend_from_slice(&name);
        for field in [entry.offset, entry.size, entry.sample_rate, entry.flags] {
            bytes.extend_from_slice(&field.to_le_bytes());
        }
        if stride == 36 {
            bytes.extend_from_slice(&entry.chunk_size.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn bag_directory_stock_and_ares_choose_the_locked_stride_branches() {
    let entry = bag_entry(12, 8, 8);
    let gaba = u32::from_le_bytes(*b"GABA");
    for (layout, first, version, stride) in [
        (BagLayout::Stock, gaba, 1, 32),
        (BagLayout::Stock, gaba, 2, 36),
        (BagLayout::Ares, 1, 77, 32),
        (BagLayout::Ares, gaba, 77, 36),
    ] {
        let bytes = idx(first, version, stride, std::slice::from_ref(&entry));
        let directory =
            parse_bag_directory(&bytes, 1_000_000, layout, AudioLimits::default(), &|| false)
                .unwrap();
        assert_eq!(
            directory.entries()[0].chunk_size,
            if stride == 36 { 8 } else { 0 }
        );
        assert_eq!(directory.entry_range(0).unwrap(), 900_000..900_008);
        assert!(directory.entry_range(1).is_err());
    }
    let ordinary_v1 = idx(gaba, 1, 32, &[entry]);
    assert!(
        parse_bag_directory(
            &ordinary_v1,
            1_000_000,
            BagLayout::Ares,
            AudioLimits::default(),
            &|| false
        )
        .is_err()
    );
    assert!(
        parse_bag_directory(
            &idx(gaba, 77, 36, &[]),
            0,
            BagLayout::Stock,
            AudioLimits::default(),
            &|| false
        )
        .is_err()
    );
}

#[test]
fn bag_directory_is_sorted_metadata_and_allows_large_unloaded_bag() {
    let mut entries = [bag_entry(0, 0, 2), bag_entry(0, 0, 2)];
    entries[0].name = "zeta".into();
    entries[1].name = "abcdefghijklmnop".into();
    entries[1].offset = u32::MAX;
    let mut bytes = idx(0, 2, 36, &entries);
    bytes.extend_from_slice(b"trailing core-compatible data");
    let directory = parse_bag_directory(
        &bytes,
        u64::from(u32::MAX) + 2,
        BagLayout::Stock,
        AudioLimits::default(),
        &|| false,
    )
    .unwrap();
    assert_eq!(directory.entries()[0].name, "ABCDEFGHIJKLMNOP");
    assert_eq!(directory.entries()[1].name, "ZETA");
    assert_eq!(
        directory.entry_range(0).unwrap(),
        u64::from(u32::MAX)..u64::from(u32::MAX) + 2
    );
}

#[test]
fn bag_directory_checks_count_table_ranges_memory_and_cancel() {
    let bytes = idx(0, 2, 36, &[bag_entry(0, 0, 8)]);
    let default = AudioLimits::default();
    let parse = |bytes: &[u8], bag_len, limits| {
        parse_bag_directory(bytes, bag_len, BagLayout::Stock, limits, &|| false)
    };
    assert!(
        parse(&bytes, 900_007, default)
            .unwrap_err()
            .to_string()
            .contains("range")
    );
    assert!(
        parse(&bytes[..bytes.len() - 1], 1_000_000, default)
            .unwrap_err()
            .to_string()
            .contains("table")
    );
    assert!(
        parse(
            &bytes,
            1_000_000,
            AudioLimits {
                max_directory_entries: 0,
                ..default
            }
        )
        .unwrap_err()
        .to_string()
        .contains("count")
    );
    assert!(
        parse(
            &bytes,
            1_000_000,
            AudioLimits {
                max_directory_bytes: 0,
                ..default
            }
        )
        .unwrap_err()
        .to_string()
        .contains("directory budget")
    );
    assert!(
        parse(
            &bytes,
            1_000_000,
            AudioLimits {
                max_input_bytes: bytes.len() - 1,
                ..default
            }
        )
        .is_err()
    );
    assert!(
        parse(
            &bytes,
            1_000_000,
            AudioLimits {
                max_working_bytes: bytes.len(),
                ..default
            }
        )
        .unwrap_err()
        .to_string()
        .contains("working budget")
    );
    assert!(
        parse_bag_directory(&bytes, 1_000_000, BagLayout::Stock, default, &|| true)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    let mut hostile = idx(0, 2, 36, &[]);
    hostile[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(
        parse(&hostile, 0, default)
            .unwrap_err()
            .to_string()
            .contains("count")
    );
}

// Keep the fixture checksum independent of the production CRC library.
fn stamp_crc(page: &mut [u8]) {
    page[22..26].fill(0);
    let mut crc = 0u32;
    for &byte in page.iter() {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    page[22..26].copy_from_slice(&crc.to_le_bytes());
}

fn ogg_page(flags: u8, granule: i64, sequence: u32, packets: &[&[u8]]) -> Vec<u8> {
    let mut laces = Vec::new();
    let mut payload = Vec::new();
    for &packet in packets {
        laces.extend(std::iter::repeat_n(255, packet.len() / 255));
        laces.push((packet.len() % 255) as u8);
        payload.extend_from_slice(packet);
    }
    assert!(laces.len() <= 255);
    let mut page = b"OggS\0".to_vec();
    page.push(flags);
    page.extend_from_slice(&granule.to_le_bytes());
    page.extend_from_slice(&7u32.to_le_bytes());
    page.extend_from_slice(&sequence.to_le_bytes());
    page.extend_from_slice(&0u32.to_le_bytes());
    page.push(laces.len() as u8);
    page.extend(laces);
    page.extend(payload);
    stamp_crc(&mut page);
    page
}

#[test]
fn ogg_crc_ignores_stored_checksum_and_checks_cancellation_at_4_kib() {
    // 27 header bytes + 16 laces + 4054 payload bytes cross the boundary by one.
    let mut page = ogg_page(0, 960, 2, &[&[0x5a; 4054]]);
    assert_eq!(page.len(), 4097);
    let expected = word32(&page, 22);
    page[22..26].fill(0xff);
    assert_eq!(ogg_crc(&page, &|| false).unwrap(), expected);
    assert_eq!(&page[22..26], &[0xff; 4]);
    let calls = Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() == 2
    };
    let err = ogg_crc(&page, &cancelled).unwrap_err();
    assert_eq!(err.to_string(), "audio preview cancelled");
}

fn opus(channels: u8, skip: u16, end: i64, packets: &[&[u8]]) -> Vec<u8> {
    let mut head = b"OpusHead".to_vec();
    head.extend_from_slice(&[1, channels]);
    head.extend_from_slice(&skip.to_le_bytes());
    head.extend_from_slice(&48_000u32.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes());
    head.push(0);
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&[0; 8]);
    let mut bytes = ogg_page(2, 0, 0, &[&head]);
    bytes.extend(ogg_page(0, 0, 1, &[&tags]));
    bytes.extend(ogg_page(4, end, 2, packets));
    bytes
}

#[test]
fn opus_mono_stereo_preskip_and_end_trim_match_core() {
    for channels in [1, 2] {
        let packet = [if channels == 1 { 0xf8 } else { 0xfc }, 0xff, 0xfe];
        let bytes = opus(channels, 120, 1700, &[&packet, &packet]);
        let expected = opus_file::decode(&bytes).unwrap();
        let clip = decode_file(&bytes, AudioFormat::Opus);
        assert_eq!(clip.metadata.codec, AudioCodec::Opus);
        assert_eq!(clip.sample_rate, 48_000);
        assert_eq!(clip.channels, u16::from(channels));
        assert_eq!(clip.metadata.decoded_frames, 1580);
        assert_pcm(&clip, &expected.samples_i16);
    }
}

#[test]
fn opus_budget_counts_all_decoded_frames_including_trimmed_frames() {
    let bytes = opus(1, 120, 800, &[&[0xf8, 0xff, 0xfe]]);
    error(
        &bytes,
        AudioSelection::File(AudioFormat::Opus),
        AudioLimits {
            max_pcm_bytes: 1919,
            ..AudioLimits::default()
        },
        "PCM exceeds",
    );
    error(
        &bytes,
        AudioSelection::File(AudioFormat::Opus),
        AudioLimits {
            max_working_bytes: OPUS_WORKSPACE,
            ..AudioLimits::default()
        },
        "working byte budget",
    );
}

#[test]
fn opus_rejects_crc_sequence_truncation_chaining_and_bad_granules() {
    let bytes = opus(1, 0, 960, &[&[0xf8, 0xff, 0xfe]]);
    let selection = || AudioSelection::File(AudioFormat::Opus);
    let limits = AudioLimits::default();
    let last = bytes
        .windows(4)
        .rposition(|window| window == b"OggS")
        .unwrap();
    let mut bad = bytes.clone();
    *bad.last_mut().unwrap() ^= 1;
    error(&bad, selection(), limits, "CRC");
    error(
        &bytes[..bytes.len() - 1],
        selection(),
        limits,
        "truncated Ogg",
    );
    let mut bad = bytes.clone();
    bad[last + 18] = 8;
    stamp_crc(&mut bad[last..]);
    error(&bad, selection(), limits, "sequence");
    let mut chained = bytes.clone();
    chained.extend_from_slice(&bytes);
    error(&chained, selection(), limits, "trailing Ogg");
    error(
        &opus(1, 0, 961, &[&[0xf8, 0xff, 0xfe]]),
        selection(),
        limits,
        "granule",
    );
    error(
        &opus(3, 0, 960, &[&[0xf8, 0xff, 0xfe]]),
        selection(),
        limits,
        "channel mapping",
    );
    error(&bytes[..last], selection(), limits, "no EOS");
}

#[test]
fn opus_invalid_fully_trimmed_packet_cannot_hide_behind_core_eof() {
    // TOC says two VBR frames, but the packet has no framing length byte.
    // The first valid packet already fills the entire original EOS length.
    let bytes = opus(1, 0, 960, &[&[0xf8, 0xff, 0xfe], &[0xfa]]);
    error(
        &bytes,
        AudioSelection::File(AudioFormat::Opus),
        AudioLimits::default(),
        "ended early",
    );
}

#[test]
fn opus_rejects_oversized_packets_before_decoder_allocation_and_is_cancellable() {
    let packet = vec![0xf8; MAX_OPUS_AUDIO_PACKET_BYTES + 1];
    // A continued oversized packet needs two pages, assembled below by splitting
    // a valid packet page before its last segment.
    let mut bytes = opus(1, 0, 960, &[&[0xf8, 0xff, 0xfe]]);
    let last = bytes
        .windows(4)
        .rposition(|window| window == b"OggS")
        .unwrap();
    bytes.truncate(last);
    let mut first = ogg_page(0, -1, 2, &[&packet[..65_024]]);
    // 65024 = 254*255+254. Turn its last segment into a continuing 255.
    first[27 + 254] = 255;
    first.push(packet[65_024]);
    stamp_crc(&mut first);
    bytes.extend(first);
    bytes.extend(ogg_page(5, 960, 3, &[&packet[65_025..]]));
    error(
        &bytes,
        AudioSelection::File(AudioFormat::Opus),
        AudioLimits::default(),
        "packet budget",
    );
    let calls = Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() == 5
    };
    let valid = opus(1, 0, 960, &[&[0xf8, 0xff, 0xfe]]);
    assert!(
        decode(
            &valid,
            &AudioSelection::File(AudioFormat::Opus),
            AudioLimits::default(),
            &cancelled
        )
        .unwrap_err()
        .to_string()
        .contains("cancelled")
    );
}

#[test]
fn opus_bare_eos_and_multiple_audio_pages_keep_exact_length() {
    let packet = [0xf8, 0xff, 0xfe];
    let mut bytes = opus(1, 120, 960, &[&packet]);
    let last = bytes
        .windows(4)
        .rposition(|window| window == b"OggS")
        .unwrap();
    bytes.truncate(last);
    bytes.extend(ogg_page(0, 960, 2, &[&packet]));
    bytes.extend(ogg_page(0, 1920, 3, &[&packet]));
    bytes.extend(ogg_page(4, 1920, 4, &[&[]]));
    let clip = decode_file(&bytes, AudioFormat::Opus);
    assert_eq!(clip.metadata.decoded_frames, 1800);
    assert_pcm(&clip, &opus_file::decode(&bytes).unwrap().samples_i16);
}

#[test]
fn opus_corrupt_tags_and_invalid_toc_are_explicit_errors() {
    let mut bytes = opus(1, 0, 960, &[&[0xf8, 0xff, 0xfe]]);
    let pages: Vec<_> = bytes
        .windows(4)
        .enumerate()
        .filter_map(|(at, value)| (value == b"OggS").then_some(at))
        .collect();
    let tags = bytes
        .windows(8)
        .position(|value| value == b"OpusTags")
        .unwrap();
    bytes[tags + 8..tags + 12].copy_from_slice(&u32::MAX.to_le_bytes());
    stamp_crc(&mut bytes[pages[1]..pages[2]]);
    error(
        &bytes,
        AudioSelection::File(AudioFormat::Opus),
        AudioLimits::default(),
        "headers",
    );
    error(
        &opus(1, 0, 960, &[&[0xfb]]),
        AudioSelection::File(AudioFormat::Opus),
        AudioLimits::default(),
        "frame count",
    );
}

#[test]
fn cancellation_interrupts_ima_aud_and_directory_preflight() {
    let mut ima = Vec::new();
    for _ in 0..128 {
        ima.extend(mono_ima());
    }
    for (bytes, format) in [
        (wav(0x11, 4, 1, 8, &ima), AudioFormat::Wav),
        (aud(1, 0, &[&[63; 1024]]), AudioFormat::Aud),
    ] {
        let calls = Cell::new(0);
        let cancelled = || {
            calls.set(calls.get() + 1);
            calls.get() >= 8
        };
        assert!(
            decode(
                &bytes,
                &AudioSelection::File(format),
                AudioLimits::default(),
                &cancelled
            )
            .unwrap_err()
            .to_string()
            .contains("cancelled")
        );
        assert_eq!(calls.get(), 8);
    }
    let bytes = idx(0, 2, 36, &vec![bag_entry(0, 0, 8); 128]);
    let calls = Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() >= 8
    };
    assert!(
        parse_bag_directory(
            &bytes,
            1_000_000,
            BagLayout::Stock,
            AudioLimits::default(),
            &cancelled
        )
        .unwrap_err()
        .to_string()
        .contains("cancelled")
    );
    assert_eq!(calls.get(), 8);
}
