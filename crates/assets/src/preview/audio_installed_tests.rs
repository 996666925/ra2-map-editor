//! Opt-in audit of the production installation-only audio preview path.
//! Only metadata survives each clip iteration. No playback or fixture overlays.
use super::*;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, collections::BTreeSet, fs, path::Path};

#[derive(Default, Serialize)]
struct ClipTotals {
    clips: usize,
    frames: u64,
    samples: u64,
    decoded_f32_bytes: u64,
}

/// Consumes the response so its PCM Arc and waveform are dropped before the
/// next Backend request, including validation failures. The report holds JSON.
fn clip_record(
    resource: AudioResource,
    limits: PreviewLimits,
    totals: &mut BTreeMap<String, ClipTotals>,
) -> Result<Value> {
    let clip = resource
        .clip
        .context("audio response has no decoded clip")?;
    ensure!(clip.sample_rate > 0, "decoded sample rate is zero");
    ensure!(
        matches!(clip.channels, 1 | 2),
        "unsupported decoded channels"
    );
    ensure!(!clip.samples.is_empty(), "decoded clip is empty");
    ensure!(
        clip.samples
            .len()
            .is_multiple_of(usize::from(clip.channels)),
        "decoded interleaved frame is incomplete"
    );
    let frames = (clip.samples.len() / usize::from(clip.channels)) as u64;
    ensure!(
        frames == clip.metadata.decoded_frames,
        "frame metadata mismatch"
    );
    ensure!(
        clip.metadata.duration_seconds.is_finite()
            && (clip.metadata.duration_seconds - frames as f64 / f64::from(clip.sample_rate)).abs()
                <= f64::EPSILON * clip.metadata.duration_seconds.max(1.0),
        "duration metadata mismatch"
    );
    ensure!(
        clip.samples.iter().all(|sample| sample.is_finite()),
        "decoded samples contain nonfinite values"
    );
    let sample_bytes = std::mem::size_of_val(clip.samples.as_ref());
    ensure!(
        sample_bytes <= limits.audio.max_sample_bytes,
        "f32 budget exceeded"
    );
    ensure!(
        !resource.waveform.is_empty() && resource.waveform.len() <= 1024,
        "waveform bin count is invalid"
    );
    ensure!(
        resource
            .waveform
            .iter()
            .all(|range| { range[0].is_finite() && range[1].is_finite() && range[0] <= range[1] }),
        "waveform contains an invalid range"
    );
    let key = format!(
        "{:?}/{}Hz/{}ch",
        clip.metadata.codec, clip.sample_rate, clip.channels
    );
    let total = totals.entry(key).or_default();
    total.clips += 1;
    total.frames += frames;
    total.samples += clip.samples.len() as u64;
    total.decoded_f32_bytes += sample_bytes as u64;
    Ok(json!({
        "status": "decoded", "name": resource.name, "source": resource.source,
        "index_name": resource.index_name, "index_source": resource.index_source,
        "bag_layout": resource.bag_layout.map(|layout| format!("{layout:?}")),
        "entry": resource.entry, "codec": format!("{:?}", clip.metadata.codec),
        "sample_rate": clip.sample_rate, "channels": clip.channels,
        "input_bytes": clip.metadata.input_bytes, "frames": frames,
        "samples": clip.samples.len(), "decoded_f32_bytes": sample_bytes,
        "duration_seconds": clip.metadata.duration_seconds,
        "waveform_bins": resource.waveform.len(),
    }))
}

#[test]
#[ignore = "real installation audio audit; set RA2_PREVIEW_AUDIO_GAME_DIR (default D:/rc2/yl)"]
fn audio_real_installation_catalog_and_bag_audit() -> Result<()> {
    let directory = std::env::var_os("RA2_PREVIEW_AUDIO_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("D:/rc2/yl"))
        .canonicalize()
        .context("audit installation directory; set RA2_PREVIEW_AUDIO_GAME_DIR")?;
    ensure!(directory.is_dir(), "audio installation must be a directory");
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .context("audit workspace root")?
        .canonicalize()?;
    ensure!(
        !workspace.starts_with(&directory),
        "audit output must be outside the installation"
    );
    let output = workspace.join("target");
    fs::create_dir_all(&output)?;
    let output = output.canonicalize()?;
    ensure!(
        !output.starts_with(&directory),
        "audit target must be outside the installation"
    );
    let output = output.join("audio-installation-audit.json");
    let source = PreviewSource {
        directory: directory.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    };
    let limits = PreviewLimits::default();
    let mut backend = Backend::open(&source, limits, &|| false)
        .context("open production installation audio backend")?;
    let standalone: Vec<_> = backend
        .catalog
        .search("", Some(AssetKind::Audio))
        .map(|entry| entry.name.clone())
        .collect();
    let mut bags = BTreeSet::from([
        "audio.bag".to_owned(),
        "audiomd.bag".to_owned(),
        "ares.bag".to_owned(),
    ]);
    bags.extend((1..100).map(|index| format!("audio{index:02}.bag")));
    for entry in backend.catalog.search("", Some(AssetKind::SoundBag)) {
        let (stem, _) = entry
            .name
            .rsplit_once('.')
            .context("catalog BAG extension")?;
        bags.insert(format!("{stem}.bag"));
    }
    let missing_standalone_formats: Vec<_> = ["wav", "aud", "opus"]
        .into_iter()
        .filter(|extension| {
            !standalone.iter().any(|name| {
                name.rsplit_once('.')
                    .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(extension))
            })
        })
        .collect();
    let bag_candidates: Vec<_> = bags.iter().cloned().collect();
    let mut standalone_results = Vec::new();
    let mut bag_results = Vec::new();
    let mut absent_bags = Vec::new();
    let mut failures = Vec::new();
    let mut totals = BTreeMap::new();
    let mut entry_attempts = 0usize;
    for name in &standalone {
        let result = backend
            .decode_audio(
                &AudioRequest {
                    name: name.clone(),
                    entry: None,
                    bag_layout: None,
                },
                &|| false,
            )
            .and_then(|resource| {
                ensure!(
                    resource.directory.is_none(),
                    "standalone returned a BAG directory"
                );
                clip_record(resource, limits, &mut totals)
            });
        match result {
            Ok(record) => standalone_results.push(record),
            Err(error) => {
                let record = json!({
                    "status": "error", "phase": "standalone", "name": name,
                    "error": format!("{error:#}"),
                });
                failures.push(record.clone());
                standalone_results.push(record);
            }
        }
    }
    for name in bags {
        let stem = name.strip_suffix(".bag").context("candidate BAG suffix")?;
        let idx_name = format!("{stem}.idx");
        // Contains probes the production mounted winner without reading payloads.
        // A lone IDX or BAG is a broken pair, never an absent-candidate skip.
        if !backend.manager.contains(&name) && !backend.manager.contains(&idx_name) {
            absent_bags.push(name);
            continue;
        }
        let request = AudioRequest {
            name: name.clone(),
            entry: None,
            bag_layout: None,
        };
        let directory = backend
            .decode_audio(&request, &|| false)
            .and_then(|resource| {
                ensure!(
                    resource.clip.is_none(),
                    "directory-only request decoded PCM"
                );
                ensure!(
                    resource.waveform.is_empty(),
                    "directory-only request produced waveform"
                );
                let directory = resource
                    .directory
                    .context("BAG response has no directory")?;
                Ok((
                    directory,
                    resource.source,
                    resource.index_source,
                    resource.bag_layout,
                ))
            });
        let (directory, bag_source, idx_source, layout) = match directory {
            Ok(directory) => directory,
            Err(error) => {
                let record = json!({
                    "status": "error", "phase": "bag_directory", "name": name,
                    "error": format!("{error:#}"),
                });
                failures.push(record.clone());
                bag_results.push(record);
                continue;
            }
        };
        let mut entries = Vec::new();
        let failures_before = failures.len();
        for (index, entry) in directory.entries().iter().enumerate() {
            entry_attempts += 1;
            let result = backend
                .decode_audio(
                    &AudioRequest {
                        entry: Some(index),
                        ..request.clone()
                    },
                    &|| false,
                )
                .and_then(|resource| {
                    ensure!(
                        resource.entry == Some(index),
                        "response BAG entry index changed"
                    );
                    ensure!(
                        resource.source == bag_source
                            && resource.index_source == idx_source
                            && resource.bag_layout == layout,
                        "BAG source or layout changed during audit"
                    );
                    let decoded_entry = resource
                        .directory
                        .as_ref()
                        .and_then(|directory| directory.entries().get(index))
                        .context("response has no selected directory entry")?;
                    ensure!(
                        decoded_entry.name == entry.name
                            && decoded_entry.offset == entry.offset
                            && decoded_entry.size == entry.size
                            && decoded_entry.flags == entry.flags
                            && decoded_entry.sample_rate == entry.sample_rate
                            && decoded_entry.chunk_size == entry.chunk_size,
                        "BAG directory entry changed during audit"
                    );
                    clip_record(resource, limits, &mut totals)
                });
            let mut record = match result {
                Ok(record) => record,
                Err(error) => {
                    let record = json!({
                        "status": "error", "phase": "bag_entry", "name": name,
                        "entry": index, "entry_name": entry.name,
                        "error": format!("{error:#}"),
                    });
                    failures.push(record.clone());
                    record
                }
            };
            record["entry_name"] = json!(entry.name);
            record["entry_offset"] = json!(entry.offset);
            record["entry_bytes"] = json!(entry.size);
            record["entry_flags"] = json!(entry.flags);
            record["entry_chunk_size"] = json!(entry.chunk_size);
            entries.push(record);
            if (index + 1).is_multiple_of(100) || index + 1 == directory.entries().len() {
                eprintln!(
                    "{}",
                    json!({
                        "audit": "installed_audio", "bag": name,
                        "entries_attempted": index + 1, "entries_total": directory.entries().len(),
                        "failures": failures.len() - failures_before,
                    })
                );
            }
        }
        bag_results.push(json!({
            "name": name, "source": bag_source, "index_name": idx_name,
            "index_source": idx_source, "layout": layout.map(|layout| format!("{layout:?}")),
            "entry_count": directory.entries().len(),
            "failure_count": failures.len() - failures_before, "entries": entries,
        }));
    }
    let decoded_count: usize = totals.values().map(|total| total.clips).sum();
    let report = json!({
        "directory": directory, "theater": source.theater,
        "installation_only": true, "playback_verified": false,
        "scope": {
            "standalone": "production PreviewCatalog Audio names, including sound/eva/theme INI hints",
            "bags": "catalog SoundBag stems plus audio/audiomd/ares/audio01..99; production automatic layout",
            "unidentified_names": "MIX hashes cannot generally be reversed; unlisted names and unmounted archives are outside this audit",
            "missing_standalone_formats": missing_standalone_formats,
            "missing_formats_are_verified": false,
            "pcm_retention": "one decoded response at a time; report retains metadata only",
        },
        "catalog_truncated": backend.catalog.truncated, "catalog_notes": backend.catalog.notes.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "limits": {
            "max_cached_bytes": limits.max_cached_bytes,
            "max_input_bytes": limits.audio.max_input_bytes,
            "max_pcm_bytes": limits.audio.max_pcm_bytes,
            "max_sample_bytes": limits.audio.max_sample_bytes,
            "max_working_bytes": limits.audio.max_working_bytes,
            "max_directory_entries": limits.audio.max_directory_entries,
            "max_directory_bytes": limits.audio.max_directory_bytes,
        },
        "standalone_count": standalone.len(), "bag_candidates": bag_candidates,
        "absent_bag_candidates": absent_bags, "present_bag_count": bag_results.len(),
        "bag_entry_attempts": entry_attempts, "decoded_clip_count": decoded_count,
        "codec_rate_channel_totals": totals, "failure_count": failures.len(),
        "failures": failures, "standalone": standalone_results, "bags": bag_results,
    });
    fs::write(&output, serde_json::to_vec_pretty(&report)?)?;
    eprintln!(
        "{}",
        json!({
            "audit": "installed_audio", "report": output,
            "decoded_clips": decoded_count, "bag_entry_attempts": entry_attempts,
            "failures": failures.len(), "codec_rate_channel_totals": totals,
        })
    );
    ensure!(
        !backend.catalog.truncated,
        "installation audio catalog truncated; see {}",
        output.display()
    );
    ensure!(
        decoded_count > 0,
        "no installation audio decoded; see {}",
        output.display()
    );
    ensure!(
        failures.is_empty(),
        "{} installation audio failures; see {}",
        failures.len(),
        output.display()
    );
    Ok(())
}
