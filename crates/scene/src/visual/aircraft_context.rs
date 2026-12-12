//! Bounded draw-list extraction for fixed-projection Aircraft inspection.
//!
//! Extracts an immutable draw list and optionally composes frozen sprites with
//! the publication raster. This is not a depth adapter: replacement sprites
//! must use native world Z, not the GLB rasterizer's private triangle depth.
use super::{Draw, ObjectPreviewImage, Surface, ViewOptions, VisualScene};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const MAX_SIDE: f32 = 8192.;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

/// One operation in the original published draw order.
#[derive(Clone)]
pub enum AircraftContextCommand {
    /// Unchanged native draw and its shared source material. `draw.surface` is
    /// the original scene index; consumers must use `surface`, not index a
    /// compacted table with that value. Coordinates remain in world pixels.
    Existing { draw: Draw, surface: Arc<Surface> },
    /// Replace the selected Aircraft's shadow at its cached shadow-pass start.
    ShadowSlot,
    /// Replace the selected Aircraft's body at its cached body-pass start.
    BodySlot,
}

/// GPU-readback or other caller-supplied sprite with already resolved native Z.
/// `surface.depth` and `draw.base` must be native scene depths, never raw GLB
/// triangle depths. `draw.surface` is ignored and remapped during composition.
#[derive(Clone)]
pub struct ContextSprite {
    pub surface: Arc<Surface>,
    pub draw: Draw,
}

/// Immutable, self-contained draw sequence, independent of the source lifetime.
/// Extraction generates no pixels, new depth values, or replacement sprites.
/// Optional CPU composition is available through `raster_controlled`.
#[derive(Clone)]
pub struct AircraftContextSnapshot {
    owner: u64,
    bounds: egui::Rect,
    size: [u32; 2],
    commands: Vec<AircraftContextCommand>,
}

impl AircraftContextSnapshot {
    pub fn owner(&self) -> u64 {
        self.owner
    }

    /// Exact requested world-pixel rectangle; extraction does not move draws.
    pub fn bounds(&self) -> egui::Rect {
        self.bounds
    }

    /// Ceil-rounded dimensions for a future raster, budgeted before extraction.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn commands(&self) -> &[AircraftContextCommand] {
        &self.commands
    }

    /// Compose a frozen context using the same native CPU raster as publication.
    /// Replacements are inserted once at their named slots; `None` leaves that
    /// slot empty. All buffers are shared and only draw surface indices change.
    /// Body/shadow semantics are validated, not silently coerced. View options
    /// are forwarded unchanged (notably, `objects = false` hides replacements).
    pub fn raster_controlled(
        &self,
        body: Option<ContextSprite>,
        shadow: Option<ContextSprite>,
        options: ViewOptions,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ObjectPreviewImage> {
        crate::work::checkpoint(cancelled)?;
        if let Some(body) = &body {
            validate_replacement(body, self.owner, false)?;
        }
        if let Some(shadow) = &shadow {
            validate_replacement(shadow, self.owner, true)?;
        }
        let mut visual = VisualScene::default();
        let mut surfaces = HashMap::new();
        for (index, command) in self.commands.iter().enumerate() {
            if index % 128 == 0 {
                crate::work::checkpoint(cancelled)?;
            }
            let sprite = match command {
                AircraftContextCommand::Existing { draw, surface } => Some((draw, surface)),
                AircraftContextCommand::ShadowSlot => {
                    shadow.as_ref().map(|s| (&s.draw, &s.surface))
                }
                AircraftContextCommand::BodySlot => body.as_ref().map(|s| (&s.draw, &s.surface)),
            };
            if let Some((draw, surface)) = sprite {
                let slot = *surfaces.entry(Arc::as_ptr(surface)).or_insert_with(|| {
                    let slot = visual.surfaces.len();
                    visual.surfaces.push(Arc::clone(surface));
                    slot
                });
                visual.draws.push(Draw {
                    surface: slot,
                    ..draw.clone()
                });
            }
        }
        let rgba = visual.raster_controlled(self.bounds, self.size, options, cancelled)?;
        crate::work::checkpoint(cancelled)?;
        Ok(ObjectPreviewImage {
            size: self.size,
            rgba,
        })
    }
}

impl VisualScene {
    /// Extract intersecting published draws and ordered Aircraft replacement slots.
    ///
    /// All selected record passes are excluded, including ownerless shadows and
    /// owned leaves outside those ranges. Non-empty separately sorted turret
    /// passes are unsupported: folding them into one body slot loses ordering.
    /// Slots survive clipping and empty source passes, including starts at EOF.
    /// Unrelated draws retain their order, ties, depth and blend metadata.
    ///
    /// Buffer validation is restricted to retained intersecting surfaces. An
    /// unexcluded draw with an invalid index/position cannot be bounded safely
    /// and is rejected, rather than silently hiding possibly visible content.
    pub fn aircraft_context_controlled(
        &self,
        owner: u64,
        bounds: egui::Rect,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<AircraftContextSnapshot> {
        crate::work::checkpoint(cancelled)?;
        let extent = bounds.size();
        ensure!(
            bounds.is_finite()
                && extent.x.is_finite()
                && extent.y.is_finite()
                && extent.x > 0.
                && extent.y > 0.
                && extent.x <= MAX_SIDE
                && extent.y <= MAX_SIDE,
            "Invalid Aircraft context bounds (positive finite sides up to 8192 required)"
        );
        let size = [extent.x.ceil() as u32, extent.y.ceil() as u32];
        ensure!(
            u64::from(size[0]) * u64::from(size[1]) <= MAX_PIXELS,
            "Aircraft context exceeds the 16-megapixel budget"
        );
        let identity = self
            .owners
            .get(&owner)
            .context("Aircraft owner is missing")?;
        let record = self
            .records
            .get(&(owner, false))
            .context("Aircraft record passes are missing")?;
        ensure!(
            identity.0 == "Aircraft"
                && record.record.section == "Aircraft"
                && identity.1 == record.record.key,
            "Selected owner is not a matching published Aircraft record"
        );
        let mut ranges = record.passes.to_vec();
        if let Some(turret) = self.records.get(&(owner, true)) {
            ensure!(
                turret.record == record.record,
                "Ambiguous Aircraft turret record identity"
            );
            validate_ranges(&turret.passes, self.draws.len())?;
            ensure!(
                turret.passes.iter().all(|range| range.is_empty()),
                "Ambiguous Aircraft turret passes require independent replacement slots"
            );
            ranges.extend(turret.passes.iter().cloned());
        }
        validate_ranges(&record.passes, self.draws.len())?;
        let shadow_slot = record.passes[1].start;
        let body_slot = record.passes[2].start;
        let mut commands = Vec::new();
        let mut validated = HashSet::new();
        // Walk source indices, not hash buckets, so ties and empty insertion
        // boundaries cannot be reordered. Large off-anchor art is tested by
        // its actual surface rectangle rather than an owner/cell bounding box.
        for index in 0..=self.draws.len() {
            if index % 128 == 0 {
                crate::work::checkpoint(cancelled)?;
            }
            if index == shadow_slot {
                commands.push(AircraftContextCommand::ShadowSlot);
            }
            if index == body_slot {
                commands.push(AircraftContextCommand::BodySlot);
            }
            let Some(draw) = self.draws.get(index) else {
                break;
            };
            let selected_range = ranges.iter().any(|range| range.contains(&index));
            if selected_range {
                ensure!(
                    draw.owner.is_none() || draw.owner == Some(owner),
                    "Aircraft pass range contains another owner's draw"
                );
            }
            if selected_range || draw.owner == Some(owner) {
                continue;
            }
            ensure!(
                draw.position.iter().all(|v| v.is_finite()),
                "Invalid Aircraft context draw position at {index}"
            );
            let surface = self
                .surfaces
                .get(draw.surface)
                .with_context(|| format!("Invalid Aircraft context surface index at {index}"))?;
            let rect = egui::Rect::from_min_size(
                draw.position.into(),
                egui::vec2(surface.size[0] as f32, surface.size[1] as f32),
            );
            // Strict positive-area overlap: a shared edge has no drawn pixels.
            if rect.max.x <= bounds.min.x
                || rect.min.x >= bounds.max.x
                || rect.max.y <= bounds.min.y
                || rect.min.y >= bounds.max.y
            {
                continue;
            }
            if validated.insert(draw.surface) {
                validate_surface(surface)?;
            }
            validate_draw(draw)?;
            commands.push(AircraftContextCommand::Existing {
                draw: draw.clone(),
                surface: Arc::clone(surface),
            });
        }
        crate::work::checkpoint(cancelled)?;
        Ok(AircraftContextSnapshot {
            owner,
            bounds,
            size,
            commands,
        })
    }
}

fn validate_ranges(ranges: &[std::ops::Range<usize>; 3], length: usize) -> Result<()> {
    ensure!(
        ranges.iter().all(|r| r.start <= r.end && r.end <= length)
            && ranges.windows(2).all(|r| r[0].end <= r[1].start),
        "Invalid Aircraft pass ranges"
    );
    Ok(())
}

fn validate_surface(surface: &Surface) -> Result<()> {
    let pixels = usize::try_from(u64::from(surface.size[0]) * u64::from(surface.size[1]))?;
    let rgba = pixels
        .checked_mul(4)
        .context("Aircraft context surface size overflow")?;
    ensure!(
        pixels > 0
            && pixels as u64 <= MAX_PIXELS
            && surface.size.iter().all(|&side| side <= MAX_SIDE as u32),
        "Invalid Aircraft context surface dimensions or budget"
    );
    ensure!(
        surface.rgba.len() == rgba && surface.depth.len() == pixels,
        "Invalid Aircraft context surface color/depth buffers"
    );
    ensure!(
        surface.original.is_empty() || surface.original.len() == rgba,
        "Invalid Aircraft context original buffer"
    );
    ensure!(
        surface.framework.is_empty() || surface.framework.len() == rgba,
        "Invalid Aircraft context framework buffer"
    );
    ensure!(
        surface.unlit.is_empty() || surface.unlit.len() == pixels,
        "Invalid Aircraft context unlit buffer"
    );
    ensure!(
        matches!(surface.blend, 0 | 1 | 2 | 4 | 6),
        "Invalid Aircraft context packed blend selector"
    );
    Ok(())
}

fn validate_draw(draw: &Draw) -> Result<()> {
    ensure!(
        draw.position.iter().all(|v| v.is_finite()),
        "Invalid Aircraft context draw position"
    );
    ensure!(
        draw.tint.iter().all(|v| v.is_finite()),
        "Invalid Aircraft context draw tint"
    );
    // Both the CPU raster and WGSL form base + a u16 pixel depth before clamp.
    ensure!(
        draw.base.checked_add(i32::from(u16::MAX)).is_some(),
        "Aircraft context native depth addition would overflow"
    );
    Ok(())
}

fn validate_replacement(sprite: &ContextSprite, owner: u64, shadow: bool) -> Result<()> {
    validate_surface(&sprite.surface)?;
    validate_draw(&sprite.draw)?;
    ensure!(
        sprite.draw.layer == 2 && !sprite.draw.writes,
        "Aircraft replacement must be a layer-2 read-only native draw"
    );
    ensure!(
        sprite.surface.blend == if shadow { 1 } else { 0 },
        "Aircraft replacement requires body blend 0 or RGB565 shadow blend 1"
    );
    ensure!(
        sprite.draw.owner == if shadow { None } else { Some(owner) },
        "Aircraft replacement requires selected-owner body or ownerless shadow"
    );
    Ok(())
}
