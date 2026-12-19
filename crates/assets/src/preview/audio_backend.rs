//! Audio uses the same mounted winner and applied revision as image/model previews.
use super::*;
use crate::preview::audio::{self, AudioFormat, AudioSelection};
use ra2_map_i18n::tr;

impl Backend {
    pub fn decode_audio(
        &mut self,
        request: &AudioRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<AudioResource> {
        check(cancelled)?;
        let name = request.name.trim();
        validate_name(name)?;
        self.pictures.clear();
        self.picture_key.clear();
        let kind = AssetKind::from_name(name).context(tr!(media.unknown_audio_format))?;
        ensure!(
            matches!(kind, AssetKind::Audio | AssetKind::SoundBag),
            tr!(media.audio_resource_required)
        );
        let wanted = if kind == AssetKind::SoundBag {
            let (stem, _) = name
                .rsplit_once('.')
                .context(tr!(media.bag_idx_extension_required))?;
            vec![
                format!("{stem}.bag").to_ascii_lowercase(),
                format!("{stem}.idx").to_ascii_lowercase(),
            ]
        } else {
            vec![name.to_ascii_lowercase()]
        };
        // Keep a single sound bank's immutable first-read snapshots between
        // entry requests. A different resource drops every previous cache.
        if self.retained.len() != wanted.len()
            || wanted.iter().any(|name| !self.retained.contains_key(name))
        {
            self.manager = open_manager(&self.source, &self._view, &self.root)?;
            self.retained.clear();
        }
        let mut limits = self.limits.audio;
        if kind == AssetKind::Audio || request.entry.is_some() {
            // The output waveform survives beside the decoded shared PCM.
            limits.max_working_bytes = limits
                .max_working_bytes
                .checked_sub(1024 * std::mem::size_of::<[f32; 2]>())
                .context(tr!(media.audio_waveform_exceeds_working_budget))?;
        }
        if kind == AssetKind::Audio {
            ensure!(
                request.entry.is_none(),
                tr!(media.standalone_audio_file_no_bag_entry)
            );
            let asset = self
                .manager
                .resolve_ref_bounded(
                    name,
                    limits
                        .max_input_bytes
                        .min(limits.max_working_bytes / 2)
                        .min(self.limits.max_cached_bytes),
                )?
                .with_context(|| tr!(media.missing_audio_resource_name, name = name))?;
            self.retained
                .insert(name.to_ascii_lowercase(), asset.bytes.len());
            check(cancelled)?;
            let extension = name
                .rsplit_once('.')
                .context(tr!(media.audio_extension_required))?
                .1;
            let format = match extension.to_ascii_lowercase().as_str() {
                "wav" => AudioFormat::Wav,
                "aud" => AudioFormat::Aud,
                "opus" => AudioFormat::Opus,
                _ => anyhow::bail!(tr!(
                    media.unsupported_audio_extension_extension,
                    extension = extension
                )),
            };
            let clip = audio::decode(
                asset.bytes,
                &AudioSelection::File(format),
                limits,
                cancelled,
            )?;
            return Ok(AudioResource {
                bag_layout: None,
                name: name.into(),
                source: asset.source_archive.into(),
                index_name: None,
                index_source: None,
                directory: None,
                entry: None,
                waveform: waveform(&clip, cancelled)?,
                clip: Some(clip),
            });
        }
        let (stem, _) = name
            .rsplit_once('.')
            .context(tr!(media.bag_idx_extension_required))?;
        let bag_name = format!("{stem}.bag");
        let idx_name = format!("{stem}.idx");
        let idx = self
            .manager
            .resolve_ref_bounded(
                &idx_name,
                limits
                    .max_input_bytes
                    .min(limits.max_working_bytes / 8)
                    .min(self.limits.max_cached_bytes),
            )?
            .with_context(|| tr!(media.missing_companion_idx_idx_name, idx_name = idx_name))?;
        self.retained
            .insert(idx_name.to_ascii_lowercase(), idx.bytes.len());
        let idx_source = idx.source_archive.to_owned();
        let remaining = limits.max_working_bytes.saturating_sub(idx.bytes.len());
        // Loose resolution briefly holds its Vec and immutable snapshot. A mapped
        // MIX is borrowed, but the same conservative cap also bounds its decode.
        let bag = self
            .manager
            .resolve_ref_bounded(
                &bag_name,
                (remaining / 2).min(self.limits.max_cached_bytes.saturating_sub(idx.bytes.len())),
            )?
            .with_context(|| tr!(media.missing_companion_bag_bag_name, bag_name = bag_name))?;
        self.retained
            .insert(bag_name.to_ascii_lowercase(), bag.bytes.len());
        check(cancelled)?;
        limits.max_working_bytes = remaining.saturating_sub(bag.bytes.len());
        limits.max_directory_bytes = limits.max_directory_bytes.min(limits.max_working_bytes / 4);
        let layout = request.bag_layout.unwrap_or(if self.manager.ships_ares() {
            audio::BagLayout::Ares
        } else {
            audio::BagLayout::Stock
        });
        let directory = audio::parse_bag_directory(
            idx.bytes,
            bag.bytes.len() as u64,
            layout,
            limits,
            cancelled,
        )?;
        // Keep the entire retained BAG and index metadata in the same ledger.
        limits.max_working_bytes = limits.max_working_bytes.saturating_sub(
            directory
                .entries()
                .len()
                .saturating_mul(std::mem::size_of::<audio::AudioBagEntry>() + 96),
        );
        let clip = if let Some(index) = request.entry {
            let range = directory.entry_range(index)?;
            let entry = directory
                .entries()
                .get(index)
                .context(tr!(media.bag_entry_out_range))?;
            let payload = bag
                .bytes
                .get(usize::try_from(range.start)?..usize::try_from(range.end)?)
                .context(tr!(media.bag_entry_range_exceeds_source))?;
            Some(audio::decode(
                payload,
                &AudioSelection::BagEntry(entry.clone()),
                limits,
                cancelled,
            )?)
        } else {
            None
        };
        check(cancelled)?;
        Ok(AudioResource {
            bag_layout: Some(layout),
            name: bag_name,
            source: bag.source_archive.into(),
            index_name: Some(idx_name),
            index_source: Some(idx_source),
            directory: Some(Arc::new(directory)),
            entry: request.entry,
            waveform: clip
                .as_ref()
                .map(|clip| waveform(clip, cancelled))
                .transpose()?
                .unwrap_or_default(),
            clip,
        })
    }
}

fn waveform(clip: &audio::AudioClip, cancelled: &dyn Fn() -> bool) -> Result<Vec<[f32; 2]>> {
    let mut bins = Vec::with_capacity(1024);
    let chunk_size = clip.samples.len().div_ceil(1024).max(1);
    for chunk in clip.samples.chunks(chunk_size) {
        check(cancelled)?;
        let mut range = [0.0f32, 0.0f32];
        for &sample in chunk {
            range[0] = range[0].min(sample);
            range[1] = range[1].max(sample);
        }
        bins.push(range);
    }
    Ok(bins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;
    use std::fs;

    fn backend(fixture: &Fixture, limits: PreviewLimits) -> Backend {
        Backend::open(
            &PreviewSource {
                directory: fixture.0.clone(),
                resources: None,
                theater: "TEMPERATE".into(),
                bundled_ice: false,
                revision: String::new(),
            },
            limits,
            &|| false,
        )
        .unwrap()
    }

    fn request(name: &str, entry: Option<usize>) -> AudioRequest {
        AudioRequest {
            name: name.into(),
            entry,
            bag_layout: None,
        }
    }

    fn wav() -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(40u32.to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        for value in [1u16, 1] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(8000u32.to_le_bytes());
        bytes.extend(16000u32.to_le_bytes());
        for value in [2u16, 16] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(b"data");
        bytes.extend(4u32.to_le_bytes());
        bytes.extend(i16::MIN.to_le_bytes());
        bytes.extend(i16::MAX.to_le_bytes());
        bytes
    }

    fn bank(fixture: &Fixture) {
        let mut idx = Vec::new();
        for value in [0u32, 1, 1] {
            idx.extend(value.to_le_bytes());
        }
        idx.extend(b"VOICE");
        idx.resize(28, 0);
        for value in [2u32, 4, 8000, 4] {
            idx.extend(value.to_le_bytes());
        }
        fs::write(fixture.0.join("audio.idx"), idx).unwrap();
        fs::write(
            fixture.0.join("audio.bag"),
            [99, 88, 0, 128, 255, 127, 77, 66],
        )
        .unwrap();
    }

    #[test]
    fn audio_ini_hints_discover_mounted_samples_without_resolving_every_file() {
        let fixture = Fixture::with_startup_archives();
        let payload = wav();
        let names = ["packed.wav", "music.opus", "spoken.aud"];
        let mut archive = Vec::new();
        archive.extend((names.len() as u16).to_le_bytes());
        archive.extend(((names.len() * payload.len()) as u32).to_le_bytes());
        for (index, name) in names.iter().enumerate() {
            archive.extend(vera20k_core::assets::mix_hash::mix_hash(name).to_le_bytes());
            archive.extend(((index * payload.len()) as u32).to_le_bytes());
            archive.extend((payload.len() as u32).to_le_bytes());
        }
        for _ in names {
            archive.extend_from_slice(&payload);
        }
        fs::write(fixture.0.join("ra2md.mix"), archive).unwrap();
        fs::write(
            fixture.0.join("soundmd.ini"),
            b"[Voice]\nSounds= $packed.wav #spoken\n",
        )
        .unwrap();
        fs::write(fixture.0.join("thememd.ini"), b"[Theme]\nSound=#$music\n").unwrap();
        let backend = backend(&fixture, PreviewLimits::default());
        for name in names {
            assert!(
                backend
                    .catalog
                    .entries
                    .iter()
                    .any(|entry| entry.name == name && entry.kind == AssetKind::Audio),
                "{name}"
            );
        }
        assert!(backend.retained.is_empty());
    }

    #[test]
    fn standalone_audio_uses_catalog_winner_and_native_pcm_scale() {
        let fixture = Fixture::with_startup_archives();
        fs::write(fixture.0.join("tone.wav"), wav()).unwrap();
        let mut backend = backend(&fixture, PreviewLimits::default());
        assert!(
            backend
                .catalog
                .entries
                .iter()
                .any(|entry| entry.name == "tone.wav" && entry.kind == AssetKind::Audio)
        );
        let resource = backend
            .decode_audio(&request("tone.wav", None), &|| false)
            .unwrap();
        assert!(!resource.source.is_empty());
        let clip = resource.clip.unwrap();
        assert_eq!(clip.sample_rate, 8000);
        assert_eq!(clip.channels, 1);
        assert_eq!(&*clip.samples, &[-1., 32767. / 32768.]);
        assert_eq!(resource.waveform, vec![[-1., 0.], [0., 32767. / 32768.]]);
    }

    #[test]
    fn bag_directory_then_exact_entry_decode_supports_idx_entry_point() {
        let fixture = Fixture::with_startup_archives();
        bank(&fixture);
        let mut backend = backend(&fixture, PreviewLimits::default());
        let directory = backend
            .decode_audio(&request("audio.idx", None), &|| false)
            .unwrap();
        assert!(directory.clip.is_none());
        assert!(directory.waveform.is_empty());
        assert_eq!(directory.name, "audio.bag");
        assert_eq!(directory.directory.unwrap().entries()[0].name, "VOICE");
        let decoded = backend
            .decode_audio(&request("audio.bag", Some(0)), &|| false)
            .unwrap();
        assert_eq!(&*decoded.clip.unwrap().samples, &[-1., 32767. / 32768.]);
        assert_eq!(decoded.entry, Some(0));
        assert_eq!(backend.retained.len(), 2);
        assert_eq!(backend.retained["audio.bag"], 8);
        assert_eq!(backend.retained["audio.idx"], 44);
        assert!(
            backend
                .decode_audio(&request("audio.bag", Some(1)), &|| false)
                .is_err()
        );
    }

    #[test]
    fn switching_from_audio_to_images_accounts_for_the_engine_byte_cache() {
        let fixture = Fixture::with_startup_archives();
        let mut bytes = wav();
        bytes.resize(300, 0);
        fs::write(fixture.0.join("cached.wav"), bytes).unwrap();
        let limits = PreviewLimits {
            max_file_bytes: 64,
            max_cached_bytes: 1024,
            ..Default::default()
        };
        let mut backend = backend(&fixture, limits);
        backend
            .decode_audio(&request("cached.wav", None), &|| false)
            .unwrap();
        assert_eq!(backend.retained["cached.wav"], 300);
        backend
            .decode(
                &PreviewSelection {
                    kind: AssetKind::Shp,
                    name: "gi.shp".into(),
                    index: 0,
                    palette: PaletteSelection::Unit,
                    options: Default::default(),
                },
                &|| false,
            )
            .unwrap();
        assert!(!backend.retained.contains_key("cached.wav"));
        assert!(backend.retained.values().sum::<usize>() <= 1024);
    }

    #[test]
    fn audio_cache_and_waveform_are_admitted_before_decoding() {
        let fixture = Fixture::with_startup_archives();
        fs::write(fixture.0.join("tone.wav"), wav()).unwrap();
        bank(&fixture);
        let mut limits = PreviewLimits {
            max_cached_bytes: 47,
            ..Default::default()
        };
        let mut limited = backend(&fixture, limits);
        assert!(
            limited
                .decode_audio(&request("tone.wav", None), &|| false)
                .is_err()
        );
        assert!(
            limited
                .decode_audio(&request("audio.bag", None), &|| false)
                .is_err()
        );
        assert!(limited.retained.values().sum::<usize>() <= 47);
        limits.max_cached_bytes = 1024;
        limits.audio.max_working_bytes = 96;
        let mut limited = backend(&fixture, limits);
        let error = limited
            .decode_audio(&request("tone.wav", None), &|| false)
            .err()
            .unwrap();
        assert!(
            error
                .to_string()
                .contains(tr!(media.audio_waveform_exceeds_working_budget)),
            "{error:#}"
        );
        assert!(limited.retained.is_empty());
    }

    #[test]
    fn missing_companion_cancel_and_budgets_fail_before_publication() {
        let fixture = Fixture::with_startup_archives();
        bank(&fixture);
        let mut limits = PreviewLimits::default();
        limits.audio.max_working_bytes = 12;
        let mut limited = backend(&fixture, limits);
        assert!(
            limited
                .decode_audio(&request("audio.bag", Some(0)), &|| false)
                .is_err()
        );
        let mut normal = backend(&fixture, PreviewLimits::default());
        assert!(
            normal
                .decode_audio(&request("audio.bag", Some(0)), &|| true)
                .is_err()
        );
        let missing = Fixture::with_startup_archives();
        fs::write(missing.0.join("orphan.bag"), [0, 1]).unwrap();
        fs::write(missing.0.join("good.wav"), wav()).unwrap();
        let mut recovering = backend(&missing, PreviewLimits::default());
        assert!(
            recovering
                .decode_audio(&request("orphan.bag", None), &|| false)
                .is_err()
        );
        assert!(
            recovering
                .decode_audio(&request("good.wav", None), &|| false)
                .unwrap()
                .clip
                .is_some()
        );
    }
}

#[cfg(test)]
#[path = "audio_installed_tests.rs"]
mod installed_tests;
