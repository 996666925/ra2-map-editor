//! Stateful truecolor decoding. Source bytes stay bounded and stream-owned.
use super::picture::{PictureDecoder, PicturePlan, RasterFrame};
use super::*;
use ra2_map_i18n::tr;
use vera20k_core::assets::picture_file::find_picture;

impl Backend {
    pub(super) fn decode_raster(
        &mut self,
        selection: &PreviewSelection,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Loaded> {
        let result = self.decode_raster_inner(selection, cancelled);
        if result.is_err() {
            self.isolated_picture = None;
        }
        result
    }

    fn decode_raster_inner(
        &mut self,
        selection: &PreviewSelection,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Loaded> {
        let requested = selection.name.trim();
        let resolved = if selection.kind == AssetKind::Picture {
            find_picture(requested, |name| {
                self.manager.contains(name).then(|| name.to_owned())
            })
            .map(|(_, name)| name)
            .with_context(|| tr!(preview.image_not_found, name = requested))?
        } else {
            requested.to_owned()
        };
        let mask = if selection.kind == AssetKind::Picture
            && selection.options.picture_view != PictureView::Color
        {
            let stem = requested
                .rsplit_once('.')
                .map_or(requested, |(stem, _)| stem);
            let name = format!("{stem}.mask.png");
            Some(
                find_picture(&name, |name| {
                    self.manager.contains(name).then(|| name.to_owned())
                })
                .map(|(_, name)| name)
                .with_context(|| tr!(preview.picture_mask_not_found_name, name = name))?,
            )
        } else {
            None
        };
        // Keep at most the active image and its optional mask, not every opened movie.
        let key = format!("{resolved}|{}", mask.as_deref().unwrap_or(""));
        if self.picture_key != key {
            self.release_picture_decoders();
            // Do not retain unrelated first-read snapshots across views.
            // Reopen mappings, not the verified resource view or catalog.
            if !self.retained.is_empty() {
                self.reopen_sources()?;
            }
        }
        // Bound AssetManager's first-read snapshots independently from frame streams.
        let wanted: Vec<_> = std::iter::once(&resolved).chain(mask.iter()).collect();
        let additional = wanted
            .iter()
            .filter(|name| !self.retained.contains_key(&name.to_ascii_lowercase()))
            .count()
            .saturating_mul(self.limits.max_file_bytes);
        let retained = self.retained.values().sum::<usize>();
        let streams = self
            .pictures
            .values()
            .map(PictureDecoder::retained_bytes)
            .sum::<usize>();
        if retained.saturating_add(additional).saturating_add(streams)
            > self.limits.max_cached_bytes
        {
            self.reopen_sources()?;
        }
        self.picture_key = key;
        let mut sources = BTreeMap::new();
        let mut plans = BTreeMap::new();
        let mut isolated = false;
        // Resolve and preflight the COMPLETE pair before constructing either
        // compositor. Each stream reserves its canvases and codec workspace; frame() additionally
        // returns one caller-owned canvas. Existing streams may not yet have
        // populated their cache, so their current allocation is not a bound.
        for name in &wanted {
            check(cancelled)?;
            let key = name.to_ascii_lowercase();
            let other_sources = self
                .retained
                .iter()
                .filter(|(cached, _)| **cached != key)
                .map(|(_, size)| *size)
                .sum::<usize>();
            let existing_streams = self
                .pictures
                .values()
                .map(PictureDecoder::maximum_retained_bytes)
                .sum::<usize>();
            let available = self
                .limits
                .max_cached_bytes
                .saturating_sub(other_sources)
                .saturating_sub(existing_streams);
            let asset = self
                .manager
                .resolve_ref_bounded(name, self.limits.max_file_bytes.min(available))?
                .with_context(|| tr!(preview.image_not_found, name = name))?;
            self.retained.insert(key, asset.bytes.len());
            sources.insert((*name).clone(), asset.source_archive.to_owned());
            if selection.kind == AssetKind::Picture {
                isolated |= super::super::picture_session::is_webp(asset.bytes);
            }
        }
        // Inspect signatures for the COMPLETE pair before any native Header call.
        // A WebP hidden behind .png, or only present in the mask, isolates both.
        if selection.kind == AssetKind::Picture && !isolated {
            self.isolated_picture = None;
            for name in &wanted {
                let plan = match self.pictures.get(*name) {
                    Some(decoder) => decoder.plan(),
                    None => {
                        let asset = self
                            .manager
                            .resolve_ref_bounded(name, self.limits.max_file_bytes)?
                            .context(tr!(preview.image_unavailable_after_preflight))?;
                        PicturePlan::read(asset.bytes, self.limits, cancelled)?
                    }
                };
                plans.insert((*name).clone(), plan);
            }
        }
        // R + sum(admitted stream storage + returned C_i + transient_i). Copy from each
        // immutable VFS snapshot into S_i: no intermediate raw source clone.
        // Decoder/backup temporaries remain explicitly charged.
        // Reserve the full caches even before the first frame was requested.
        let required = plans.values().try_fold(
            self.retained.values().copied().sum::<usize>(),
            |total, plan| {
                total
                    .checked_add(plan.retained_bytes)
                    .and_then(|n| n.checked_add(plan.canvas_bytes))
                    .and_then(|n| n.checked_add(plan.temporary_bytes))
                    .context(tr!(preview.image_mask_memory_budget_overflow))
            },
        )?;
        ensure!(
            required <= self.limits.max_cached_bytes,
            tr!(preview.image_mask_exceed_cache_limit_reduce)
        );
        if let Some(mask) = &mask
            && !isolated
        {
            let main = plans
                .get(&resolved)
                .context(tr!(preview.image_preflight_plan_unavailable))?;
            let mask = plans
                .get(mask)
                .context(tr!(preview.mask_preflight_plan_unavailable))?;
            ensure!(
                main.header() == mask.header(),
                tr!(preview.picture_mask_dimensions_frame_count_do)
            );
        }
        for name in wanted {
            if selection.kind == AssetKind::Picture
                && !isolated
                && !self.pictures.contains_key(name)
            {
                check(cancelled)?;
                let asset = self
                    .manager
                    .resolve_ref_bounded(name, self.limits.max_file_bytes)?
                    .context(tr!(preview.image_unavailable_after_preflight))?;
                let plan = *plans
                    .get(name)
                    .context(tr!(preview.image_preflight_plan_unavailable))?;
                let decoder = PictureDecoder::from_plan(asset.bytes, plan, self.limits, cancelled)?;
                self.pictures.insert(name.clone(), decoder);
            }
        }
        let mut frame = if isolated {
            self.isolated_frame(&resolved, mask.as_deref(), selection, cancelled)?
        } else if selection.kind == AssetKind::Picture {
            self.pictures
                .get_mut(&resolved)
                .context(tr!(preview.image_stream_not_ready))?
                .frame(selection.index, cancelled)?
        } else {
            let asset = self
                .manager
                .resolve_ref_bounded(&resolved, self.limits.max_file_bytes)?
                .context(tr!(preview.pcx_image_no_longer_available))?;
            let mut limits = self.limits;
            // decode_pcx already counts its own input; subtract only other
            // AssetManager snapshots so that the aggregate stays bounded.
            limits.max_cached_bytes = limits.max_cached_bytes.saturating_sub(
                self.retained
                    .values()
                    .sum::<usize>()
                    .saturating_sub(asset.bytes.len()),
            );
            super::picture::decode_pcx(
                asset.bytes,
                selection.index,
                selection.options.pcx_color_key,
                limits,
                cancelled,
            )?
        };
        if let Some(mask_name) = &mask
            && !isolated
        {
            let mask_frame = self
                .pictures
                .get_mut(mask_name)
                .context(tr!(preview.mask_stream_not_ready))?
                .frame(selection.index, cancelled)?;
            ensure!(
                frame.size == mask_frame.size && frame.count == mask_frame.count,
                tr!(preview.picture_mask_dimensions_frame_count_do)
            );
            let channel = match selection.options.picture_view {
                PictureView::Color => unreachable!("mask exists only for a channel view"),
                PictureView::MaskRed => 0,
                PictureView::MaskGreen => 1,
                PictureView::MaskBlue => 2,
                PictureView::MaskAlpha => 3,
            };
            for (index, pixel) in mask_frame.rgba.as_chunks::<4>().0.iter().enumerate() {
                if index % 4096 == 0 {
                    check(cancelled)?;
                }
                let value = pixel[channel];
                // Inspect raw channel data opaquely; do not apply it as image alpha.
                frame.rgba[index * 4..index * 4 + 4].copy_from_slice(&[value, value, value, 255]);
            }
            frame.indices.clear();
        }
        let embedded = frame.embedded_palette;
        let mut loaded = loaded_raster(selection, frame);
        loaded.metadata.resolved_name = resolved.clone();
        loaded.metadata.source = sources.get(&resolved).cloned().unwrap_or_default();
        loaded.metadata.palette = LocalizedString::new(|| {
            if embedded {
                tr!(preview.embedded_palette_decoded_rgba)
            } else {
                tr!(preview.rgba_no_external_palette)
            }
            .to_owned()
        });
        loaded.metadata.view_note = LocalizedString::new(|| {
            let mut note = if let Some(mask_name) = &mask {
                let channel = match selection.options.picture_view {
                    PictureView::Color => tr!(preview.original_image),
                    PictureView::MaskRed => "R",
                    PictureView::MaskGreen => "G",
                    PictureView::MaskBlue => "B",
                    PictureView::MaskAlpha => "A",
                };
                tr!(
                    preview.mask_channel_name_source_showing_raw,
                    channel = channel,
                    name = mask_name,
                    source = sources.get(mask_name).map_or("", String::as_str)
                )
            } else if selection.kind == AssetKind::Pcx {
                if selection.options.pcx_color_key {
                    tr!(preview.pcx_magenta_color_key_enabled)
                } else {
                    tr!(preview.pcx_original_colors_no_color_key)
                }
                .to_owned()
            } else {
                tr!(preview.original_composited_rgba_no_art_scale).to_owned()
            };
            if isolated {
                let child_bytes = self
                    .picture_factory
                    .as_ref()
                    .map_or(0, |f| f.memory_limit_bytes());
                note.push('\n');
                note.push_str(&tr!(
                    preview.isolated_web_p_pair_host_source,
                    host = self.limits.max_cached_bytes >> 20,
                    child = child_bytes >> 20
                ));
            }
            note
        });
        loaded.image.info.source = loaded.metadata.source.clone();
        loaded.image.info.palette = loaded.metadata.palette.to_string();
        loaded.catalog = self.catalog.clone();
        check(cancelled)?;
        Ok(loaded)
    }

    fn isolated_frame(
        &mut self,
        main: &str,
        mask: Option<&str>,
        selection: &PreviewSelection,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<RasterFrame> {
        use super::super::{picture_session, picture_worker};
        check(cancelled)?;
        // Never retain an in-process compositor alongside a child pair.
        self.pictures.clear();
        let limits = picture_worker::Limits::from(self.limits).validate()?;
        let source_bytes = self.retained.values().try_fold(0usize, |sum, n| {
            sum.checked_add(*n)
                .context("Picture source budget overflow")
        })?;
        picture_session::admit_open(source_bytes, limits)?;
        if self.isolated_picture.is_none() {
            let factory = self
                .picture_factory
                .as_ref()
                .context(tr!(preview.web_p_preview_requires_isolated_decoder))?;
            let main = self
                .manager
                .resolve_ref_bounded(main, self.limits.max_file_bytes)?
                .context("Picture main disappeared")?;
            let mask = mask
                .map(|name| {
                    self.manager
                        .resolve_ref_bounded(name, self.limits.max_file_bytes)?
                        .context("Picture mask disappeared")
                })
                .transpose()?;
            let session = factory.open(
                main.bytes,
                mask.as_ref().map(|asset| asset.bytes),
                limits,
                cancelled,
            )?;
            picture_session::admit_sample(source_bytes, session.header(), limits)?;
            self.isolated_picture = Some(session);
        }
        let session = self
            .isolated_picture
            .as_mut()
            .context("Picture process unavailable")?;
        let header = session.header();
        picture_session::admit_sample(source_bytes, header, limits)?;
        let sample = session.sample(selection.index, selection.options.picture_view, cancelled)?;
        ensure!(
            sample.header == header
                && sample.index == selection.index
                && sample.rgba.len() == header.validate(limits)?,
            "Isolated Picture response mismatch"
        );
        check(cancelled)?;
        Ok(RasterFrame {
            size: header.size,
            count: header.frames,
            index: sample.index,
            rgba: sample.rgba,
            delay_ms: sample.delay_ms,
            embedded_palette: sample.embedded_palette,
            indices: Vec::new(),
        })
    }
}

pub(super) fn loaded_raster(selection: &PreviewSelection, frame: RasterFrame) -> Loaded {
    let metadata = PreviewMetadata {
        resolved_name: selection.name.clone(),
        frame_duration_ms: frame.delay_ms,
        view_note: "".into(),
        name: selection.name.clone(),
        kind: selection.kind,
        source: String::new(),
        palette: "".into(),
        palette_source: String::new(),
        index: frame.index,
        count: frame.count,
        available_indices: (0..frame.count).collect(),
        actual_size: frame.size,
        canvas_size: frame.size,
        offset: [0, 0],
        empty: frame.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0),
    };
    let info = AssetInfo {
        name: metadata.name.clone(),
        source: String::new(),
        palette: String::new(),
        palette_source: String::new(),
        index: metadata.index,
        count: metadata.count,
        offset: [0, 0],
        width: frame.size[0],
        height: frame.size[1],
    };
    Loaded {
        image: PreviewImage {
            width: frame.size[0],
            height: frame.size[1],
            rgba: frame.rgba,
            info,
        },
        indices: frame.indices,
        metadata,
        canvas: frame.size,
        catalog: Arc::new(PreviewCatalog::default()),
    }
}
