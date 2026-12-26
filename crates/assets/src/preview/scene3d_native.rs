//! Fixed retail CPU raster. Child of scene3d_backend to share bounded VFS reads
//! and parser/pose preflights, without building the studio mesh or companions.
use super::*;
use ra2_map_voxel::vxl_raster::{self, VxlRenderParams};
use vera20k_core::rules::house_colors::build_scheme_ramp;

// Native stores can double under UseBuffer. Reserve Vec growth/reallocation
// peak, using 64 bytes per write (the pinned PaintWrite is smaller), plus fixed
// visibility/depth, crop/depth, RGBA, and per-section native geometry scratch.
fn native_peak(grids: usize, limbs: usize, use_buffer: bool) -> Result<usize> {
    let writes = mul(grids, if use_buffer { 2 } else { 1 })?;
    add(
        mul(mul(writes, 3)?, 64)?,
        add(1024 * 1024, mul(limbs, 4096)?)?,
    )
}

struct NativeRasterInput<'a> {
    name: &'a str,
    palette_name: &'a str,
    palette: &'a Palette,
    palette_source: &'a str,
    vpl_name: &'a str,
    vpl: &'a VplFile,
    vpl_source: &'a str,
    vxl: &'a VxlFile,
    source: &'a str,
    hva_ref: Option<&'a HvaFile>,
    hva_name: Option<&'a str>,
    frame_count: usize,
}

impl Backend {
    pub(in crate::preview) fn load_aircraft_raster_pages(
        source: &PreviewSource,
        request: &scene3d::RasterSelection3d,
        limits: PreviewLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<scene3d::AircraftRasterPages3d> {
        check(cancelled)?;
        ensure!(
            limits.max_file_bytes > 0
                && limits.max_cached_bytes > 0
                && limits.max_pixels > 0
                && limits.max_dimension > 0
                && limits.max_frames > 0,
            "aircraft raster limits must be positive"
        );
        let aircraft = request
            .aircraft
            .context("aircraft pair requires aircraft inputs")?;
        ensure!(
            aircraft.pitch_radians.is_finite() && aircraft.roll_radians.is_finite(),
            "aircraft native pitch/roll must be finite"
        );
        ensure!(
            request.selection.bound_voxels.is_some(),
            "aircraft pair requires bound_voxels"
        );
        validate_bound_voxels(&request.selection)?;
        definition(source)?;
        let view = ResourceView::open(&source.directory, source.resources.as_ref(), cancelled)?;
        ensure!(
            source.revision.is_empty() || view.revision.id() == source.revision,
            "aircraft raster source revision differs from the applied resource snapshot"
        );
        let root = view.materialize(&source.theater, cancelled)?;
        check(cancelled)?;
        let manager = open_manager(source, &view, &root)?;
        // Private decoder plumbing only: no catalog is scanned, allocated or
        // exposed by this synchronous API. The resource view outlives manager.
        let mut backend = Self {
            source: source.clone(),
            catalog: Arc::new(PreviewCatalog::default()),
            view: Some(view),
            mix: Default::default(),
            archives: Default::default(),
            root,
            manager,
            limits,
            retained: BTreeMap::new(),
            pictures: BTreeMap::new(),
            picture_key: String::new(),
            picture_factory: None,
            isolated_picture: None,
        };
        let decoded = backend.decode_vxl_rasters(request, true, cancelled);
        // Release mapped resources before the materialized-view lease, also
        // when the decoder returned an error or cooperative cancellation.
        drop(backend.manager);
        let (body, shadow) = decoded?;
        let page = |loaded: Loaded| scene3d::AircraftRasterPage3d {
            image: loaded.image,
            metadata: loaded.metadata,
            canvas: loaded.canvas,
        };
        check(cancelled)?;
        Ok(scene3d::AircraftRasterPages3d {
            body: page(body),
            shadow: page(shadow.context("aircraft shadow page missing")?),
        })
    }

    pub(in crate::preview) fn decode_vxl_raster(
        &mut self,
        request: &scene3d::RasterSelection3d,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Loaded> {
        self.decode_vxl_rasters(request, false, cancelled)
            .map(|(page, _)| page)
    }

    fn decode_vxl_rasters(
        &mut self,
        request: &scene3d::RasterSelection3d,
        pair: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Loaded, Option<Loaded>)> {
        check(cancelled)?;
        let selection = &request.selection;
        let name = selection.name.trim();
        validate_name(name)?;
        let (_, extension) = name
            .rsplit_once('.')
            .context("native raster requires VXL")?;
        ensure!(
            extension.eq_ignore_ascii_case("vxl"),
            "native raster requires VXL"
        );
        // The fixed raster intentionally draws primary only, but a Rules-bound
        // selection must still name that exact primary and its exact HVA.
        validate_bound_voxels(selection)?;
        if let Some(aircraft) = &request.aircraft {
            ensure!(
                selection.bound_voxels.is_some(),
                "aircraft native raster requires bound_voxels"
            );
            ensure!(
                aircraft.pitch_radians.is_finite() && aircraft.roll_radians.is_finite(),
                "aircraft native pitch/roll must be finite"
            );
        }
        // Failed/cancelled requests must not leave stale manager snapshots.
        self.pictures.clear();
        self.picture_key.clear();
        if !pair {
            self.reopen_sources()?;
        }
        self.retained.clear();
        let limits = self.limits;
        let mut budget = Budget {
            limit: limits.max_cached_bytes,
            used: 0,
        };
        budget.charge(8192, tr!(model.budget_native_metadata))?;
        let mut dependencies = Vec::new();
        let def = definition(&self.source)?;
        let palette_name = match &selection.palette {
            PaletteSelection::Iso => def.iso_palette_name,
            PaletteSelection::Unit => def.unit_palette_name,
            PaletteSelection::Named(name) => name.trim(),
        };
        let (palette, palette_source) = self
            .scene3d_asset(
                palette_name,
                true,
                &mut budget,
                &mut dependencies,
                cancelled,
                |bytes, budget| {
                    budget.charge(4096, tr!(model.budget_native_palette))?;
                    Ok(Palette::from_bytes(bytes)?)
                },
            )?
            .context("missing native palette")?;
        let vpl_name = selection.vpl.as_deref().unwrap_or("voxels.vpl").trim();
        let (vpl, vpl_source) = self
            .scene3d_asset(
                vpl_name,
                true,
                &mut budget,
                &mut dependencies,
                cancelled,
                |bytes, budget| {
                    let pages = word(bytes, 8)?;
                    ensure!(
                        (1..=MAX_VPL_PAGES).contains(&pages),
                        "native VPL requires 1..=256 pages"
                    );
                    let page_bytes = mul(pages, 256)?;
                    ensure!(
                        add(784, page_bytes)? <= bytes.len(),
                        "native VPL truncated pages"
                    );
                    budget.charge(
                        add(page_bytes, size_of::<VplFile>())?,
                        tr!(model.budget_native_vpl_pages),
                    )?;
                    Ok(VplFile::from_bytes(bytes)?)
                },
            )?
            .context("missing native VPL")?;
        let (vxl, source) = self
            .scene3d_asset(
                name,
                true,
                &mut budget,
                &mut dependencies,
                cancelled,
                |bytes, budget| {
                    let (grids, parser_bytes) = preflight_vxl(
                        bytes,
                        limits.max_pixels.min(GeometryLimits::default().max_voxels),
                        cancelled,
                    )?;
                    budget.charge(parser_bytes, tr!(model.budget_native_vxl_parser))?;
                    let limbs = word(bytes, 20)?;
                    budget.charge(
                        native_peak(grids, limbs, request.use_buffer)?,
                        tr!(model.budget_native_draw),
                    )?;
                    let model = VxlFile::from_bytes(bytes)?;
                    preflight_native_work(&model, grids, cancelled)?;
                    Ok(model)
                },
            )?
            .context("missing primary VXL")?;
        let hva_request = hva_request(selection, name, scene3d::PartRole3d::Body)?;
        let hva_name = hva_request.as_ref().map(|(name, _)| name.as_str());
        let hva = if let Some((hva_name, required)) = &hva_request {
            self.scene3d_asset(
                hva_name,
                *required,
                &mut budget,
                &mut dependencies,
                cancelled,
                |bytes, budget| {
                    let (_, bytes_needed) = preflight_hva(bytes, &vxl, limits, cancelled)
                        .with_context(|| format!("native HVA {hva_name}"))?;
                    budget.charge(bytes_needed, tr!(model.budget_native_hva))?;
                    Ok(HvaFile::from_bytes(bytes)?)
                },
            )?
        } else {
            None
        };
        let frame_count = hva.as_ref().map_or(1, |(hva, _)| hva.frame_count as usize);
        ensure!(
            request.frame < frame_count,
            "native primary HVA frame out of range: requested={} primary_frame_count={frame_count}",
            request.frame
        );
        budget.charge(
            pose_bytes(vxl.limbs.len(), 1)?,
            tr!(model.budget_native_pose_validation),
        )?;
        budget.charge(
            mul(frame_count, size_of::<usize>())?,
            tr!(model.budget_native_frame_metadata),
        )?;
        let hva_ref = hva.as_ref().map(|(hva, _)| hva);
        // Validate every actual pose, even when only frame zero is requested.
        // Core silently substitutes missing matrices; preflight_hva forbids that.
        for frame in 0..frame_count {
            check(cancelled)?;
            let poses =
                preview_geometry::pose(&vxl, hva_ref, frame as u32).map_err(anyhow::Error::msg)?;
            for pose in &poses {
                validate_pose(pose)?;
            }
        }
        let input = NativeRasterInput {
            name,
            palette_name,
            palette: &palette,
            palette_source: &palette_source,
            vpl_name,
            vpl: &vpl,
            vpl_source: &vpl_source,
            vxl: &vxl,
            source: &source,
            hva_ref,
            hva_name,
            frame_count,
        };
        if !pair {
            return self
                .render_native_page(
                    request,
                    &input,
                    limits,
                    request.aircraft.is_some_and(|a| a.shadow_only),
                    cancelled,
                )
                .map(|page| (page, None));
        }

        // Both outputs coexist with the parser/source ledger and native scratch.
        // Keep the native peak reservation intact: do not release estimated
        // scratch to fund retained pages. Native crops are at most 256 squared.
        let strings = [
            name,
            palette_name,
            &palette_source,
            vpl_name,
            &vpl_source,
            &source,
            hva_name.unwrap_or_default(),
        ]
        .into_iter()
        .try_fold(0usize, |sum, text| add(sum, text.len()))?;
        let metadata = add(
            add(16 * 1024, mul(strings, 16)?)?,
            mul(mul(frame_count, size_of::<usize>())?, 2)?,
        )?;
        budget.charge(
            add(mul(2 * 256 * 256, 5)?, metadata)?,
            tr!(model.budget_aircraft_pages),
        )?;
        let body = self.render_native_page(request, &input, limits, false, cancelled)?;
        check(cancelled)?;
        let body_pixels = mul(body.image.width as usize, body.image.height as usize)?;
        let remaining = limits
            .max_pixels
            .checked_sub(body_pixels)
            .context("aircraft pair output pixels exceed budget")?;
        ensure!(remaining > 0, "aircraft pair output pixels exceed budget");
        let shadow = self.render_native_page(
            request,
            &input,
            PreviewLimits {
                max_pixels: remaining,
                ..limits
            },
            true,
            cancelled,
        )?;
        check(cancelled)?;
        Ok((body, Some(shadow)))
    }

    fn render_native_page(
        &self,
        request: &scene3d::RasterSelection3d,
        input: &NativeRasterInput<'_>,
        limits: PreviewLimits,
        shadow_only: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Loaded> {
        let NativeRasterInput {
            name,
            palette_name,
            palette,
            palette_source,
            vpl_name,
            vpl,
            vpl_source,
            vxl,
            source,
            hva_ref,
            hva_name,
            frame_count,
        } = *input;
        check(cancelled)?;
        let rendered_frame = if shadow_only { 0 } else { request.frame };
        let params = native_raster_params_for_page(request, shadow_only);
        let mut missing_shadow: Option<fn() -> &'static str> = None;
        let (sprite, rect) = if let Some(aircraft) =
            request.aircraft.as_ref().filter(|_| shadow_only)
        {
            let reason: Option<fn() -> &'static str> = if aircraft.no_shadow {
                Some(|| "NoShadow")
            } else if aircraft.shadow_index < 0 || aircraft.shadow_index as usize >= vxl.limbs.len()
            {
                Some(|| tr!(model.invalid_shadow_index))
            } else if aircraft.shadow_slope >= 17 {
                Some(|| tr!(model.unsupported_shadow_slope))
            } else {
                None
            };
            let shadow = if reason.is_none() {
                vxl_raster::shadow::render(
                    vxl,
                    hva_ref,
                    &params,
                    aircraft.shadow_index,
                    aircraft.considered_aircraft,
                )
            } else {
                None
            };
            check(cancelled)?;
            match shadow.filter(|s| s.palette_indices.iter().any(|&index| index != 0)) {
                Some(sprite) => {
                    let rect = [
                        sprite.offset_x as i32,
                        sprite.offset_y as i32,
                        0,
                        0,
                        sprite.width as i32,
                        sprite.height as i32,
                    ];
                    (sprite, rect)
                }
                None => {
                    missing_shadow = Some(reason.unwrap_or(|| tr!(model.empty_native_shadow)));
                    (
                        vxl_raster::VxlSprite {
                            palette_indices: vec![0],
                            depth: vec![f32::NEG_INFINITY],
                            width: 1,
                            height: 1,
                            offset_x: 0.,
                            offset_y: 0.,
                            hd: None,
                        },
                        [0, 0, 0, 0, 1, 1],
                    )
                }
            }
        } else {
            // Deliberately never call render_vxl: its fallback changes the contract.
            let prepared = vxl_raster::prepare_native_draw(vxl, hva_ref, &params, Some(vpl), None)
                .context("native prepare rejected primary VXL / HVA (no fallback)")?;
            check(cancelled)?;
            let rect = prepared.rect;
            ensure!(
                vxl_raster::crop_fits(rect),
                "native crop exceeds fixed 256x256 surface: {rect:?} (no fallback)"
            );
            ensure!(
                rect[4] as u32 <= limits.max_dimension && rect[5] as u32 <= limits.max_dimension,
                "native output dimension exceeds budget"
            );
            ensure!(
                mul(rect[4] as usize, rect[5] as usize)? <= limits.max_pixels,
                "native output pixels exceed budget"
            );
            let sprite = prepared
                .render_cpu(false)
                .context("native CPU crop rejected (no fallback)")?;
            (sprite, rect)
        };
        check(cancelled)?;
        let width = sprite.width;
        let height = sprite.height;
        ensure!(
            width > 0
                && height > 0
                && width <= limits.max_dimension
                && height <= limits.max_dimension,
            "native output dimension exceeds budget"
        );
        let pixels = mul(width as usize, height as usize)?;
        ensure!(
            pixels <= limits.max_pixels,
            "native output pixels exceed budget"
        );
        ensure!(
            sprite.palette_indices.len() == pixels,
            "native output size mismatch"
        );
        let ramp = request.remap.map(build_scheme_ramp);
        let mut rgba = Vec::with_capacity(mul(pixels, 4)?);
        for (i, &index) in sprite.palette_indices.iter().enumerate() {
            if i.is_multiple_of(4096) {
                check(cancelled)?;
            }
            if index == 0 {
                rgba.extend_from_slice(&[0; 4]);
            } else if shadow_only {
                rgba.extend_from_slice(&[0, 0, 0, 255]);
            } else {
                let color = match &ramp {
                    Some(ramp) if (16..=31).contains(&index) => ramp[(index - 16) as usize],
                    _ => palette.color(index),
                };
                rgba.extend_from_slice(&[color.r, color.g, color.b, color.a]);
            }
        }
        let offset = [rect[0], rect[1]];
        let size = [width, height];
        let view_note = LocalizedString::new(|| {
            let hva_name = hva_ref
                .and(hva_name)
                .unwrap_or_else(|| tr!(model.rigid_no_hva_bound_available));
            let mut view_note = if let Some(aircraft) = &request.aircraft {
                let status = match missing_shadow {
                    Some(reason) => tr!(model.shadow_none_reason, reason = reason()),
                    None if shadow_only => tr!(model.shadow_present).to_owned(),
                    None => tr!(model.body).to_owned(),
                };
                tr!(
                    model.fixed_native_cpu_aircraft_static_pose,
                    name = name,
                    kind = format!("{:?}", aircraft.kind),
                    primary = aircraft.primary_facing,
                    secondary = aircraft.secondary_facing,
                    facing = params.facing,
                    step = vxl_raster::voxel_facing_step(params.facing),
                    pitch = aircraft.pitch_radians,
                    roll = aircraft.roll_radians,
                    shadow_only = shadow_only,
                    slope = aircraft.shadow_slope,
                    index = aircraft.shadow_index,
                    considered = aircraft.considered_aircraft,
                    no_shadow = aircraft.no_shadow,
                    status = status,
                    frame = request.frame,
                    rendered = rendered_frame,
                    hva = hva_name,
                    vpl = vpl_name,
                    offset = format!("{offset:?}"),
                    size = format!("{size:?}")
                )
            } else {
                tr!(
                    model.fixed_native_cpu_rawprimary_name_primary,
                    name = name,
                    facing = request.facing,
                    step = vxl_raster::voxel_facing_step(request.facing),
                    use_buffer = request.use_buffer,
                    hva = hva_name,
                    frame = request.frame,
                    frames = frame_count,
                    vpl = vpl_name,
                    source = vpl_source,
                    first = vpl.first_remap,
                    last = vpl.last_remap,
                    hsv = format!("{:?}", request.remap),
                    offset = format!("{offset:?}"),
                    rect = format!("{rect:?}")
                )
            };
            if let Some(hva) = hva_ref
                && hva
                    .section_names
                    .iter()
                    .zip(&vxl.limbs)
                    .any(|(a, b)| !a.eq_ignore_ascii_case(&b.name))
            {
                view_note = tr!(model.note_hva_section_names_differ_native, note = view_note);
            }
            view_note
        });
        let empty = sprite.palette_indices.iter().all(|&index| index == 0);
        let info = AssetInfo {
            name: name.into(),
            source: source.to_owned(),
            palette: palette_name.into(),
            palette_source: palette_source.to_owned(),
            index: request.frame,
            count: frame_count,
            offset: [0, 0],
            width,
            height,
        };
        check(cancelled)?;
        Ok(Loaded {
            image: PreviewImage {
                width,
                height,
                rgba,
                info,
            },
            indices: sprite.palette_indices,
            metadata: PreviewMetadata {
                resolved_name: name.into(),
                frame_duration_ms: None,
                view_note,
                name: name.into(),
                kind: AssetKind::Vxl,
                source: source.to_owned(),
                palette: palette_name.into(),
                palette_source: palette_source.to_owned(),
                index: request.frame,
                count: frame_count,
                available_indices: (0..frame_count).collect(),
                actual_size: size,
                canvas_size: size,
                offset,
                empty,
            },
            canvas: size,
            catalog: self.catalog.clone(),
        })
    }
}

// Keep body and shadow matrix inputs separate. In particular the selected
// shadow section never inherits body tilt or the body animation frame.
#[cfg(test)]
fn native_raster_params(request: &scene3d::RasterSelection3d) -> VxlRenderParams {
    native_raster_params_for_page(request, request.aircraft.is_some_and(|a| a.shadow_only))
}

fn native_raster_params_for_page(
    request: &scene3d::RasterSelection3d,
    shadow_only: bool,
) -> VxlRenderParams {
    let mut params = VxlRenderParams {
        frame: request.frame as u32,
        facing: request.facing,
        use_buffer: request.use_buffer,
        ..Default::default()
    };
    if let Some(aircraft) = &request.aircraft {
        let facing = match aircraft.kind {
            scene3d::AircraftRasterKind3d::Fly => aircraft.secondary_facing,
            scene3d::AircraftRasterKind3d::Rocket => aircraft.primary_facing,
        };
        params.facing = vxl_raster::voxel_facing_step_u16(facing) * 8;
        if shadow_only {
            params.frame = 0;
            params.slope_type = aircraft.shadow_slope;
        } else {
            params.body_tilt = Some(match aircraft.kind {
                scene3d::AircraftRasterKind3d::Fly => vxl_raster::BodyTilt::FlyNormal {
                    aircraft_pitch: 0.0,
                    pitch: aircraft.pitch_radians,
                    roll: aircraft.roll_radians,
                },
                scene3d::AircraftRasterKind3d::Rocket => {
                    vxl_raster::BodyTilt::Rocket(aircraft.pitch_radians)
                }
            });
        }
    }
    params
}

// The native painter can read columns backwards, unlike the core VXL parser.
// Bound both traversals before its non-cancellable call. Malformed unused spans
// stop this work-only walk; the selected native painter owns validity/errors.
fn preflight_native_work(vxl: &VxlFile, grids: usize, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let body_bytes = vxl
        .limbs
        .first()
        .and_then(|l| l.native_spans.as_ref())
        .map_or(0, |s| s.body.len());
    let maximum = add(mul(grids, 32)?, mul(body_bytes, 2)?)?;
    let mut steps = 0usize;
    for limb in &vxl.limbs {
        check(cancelled)?;
        let spans = limb
            .native_spans
            .as_ref()
            .context("native VXL spans missing")?;
        let body = &spans.body;
        let [nx, ny, nz] = [limb.size_x, limb.size_y, limb.size_z].map(usize::from);
        for reverse in [false, true] {
            let table = if reverse {
                spans.end_offset
            } else {
                spans.start_offset
            };
            for col in 0..mul(nx, ny)? {
                if col.is_multiple_of(256) {
                    check(cancelled)?;
                }
                let Some(bytes) =
                    body.get(add(table, mul(col, 4)?)?..add(table, mul(col + 1, 4)?)?)
                else {
                    break;
                };
                let offset = i32::from_le_bytes(bytes.try_into()?);
                if offset < 0 {
                    continue;
                }
                let mut pos = add(spans.data_offset, offset as usize)?;
                let mut z = 0usize;
                while z < nz {
                    steps = add(steps, 1)?;
                    ensure!(
                        steps <= maximum,
                        "native VXL work budget exceeded (repeated empty spans)"
                    );
                    if steps.is_multiple_of(256) {
                        check(cancelled)?;
                    }
                    let next = (|| -> Option<(usize, usize)> {
                        if reverse {
                            let count = usize::from(*body.get(pos)?);
                            let skip_at = pos.checked_sub(2 * count + 2)?;
                            let skip = usize::from(*body.get(skip_at)?);
                            if z.checked_add(count)? > nz {
                                return None;
                            }
                            Some((
                                skip_at.saturating_sub(1),
                                z.checked_add(count)?.checked_add(skip)?,
                            ))
                        } else {
                            let skip = usize::from(*body.get(pos)?);
                            let count = usize::from(*body.get(pos.checked_add(1)?)?);
                            let end_z = z.checked_add(skip)?.checked_add(count)?;
                            if end_z > nz {
                                return None;
                            }
                            let after = pos.checked_add(2 * count + 2)?;
                            body.get(after)?;
                            Some((after.checked_add(1)?, end_z))
                        }
                    })();
                    let Some((next_pos, next_z)) = next else {
                        break;
                    };
                    pos = next_pos;
                    z = next_z;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "scene3d_native_tests.rs"]
mod tests;
