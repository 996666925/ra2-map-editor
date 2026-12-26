//! Isolated, native-size previews of the map's published object draw passes.
use super::{DepthStyle, Draw, Surface, ViewOptions, VisualScene};
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{assets::DecodedImage, map_sprites::HouseBlackoutSprite};
use ra2_map_i18n::tr;
use std::{collections::HashMap, sync::Arc};
use vera20k_core::assets::{pal_file::Color, shp_file::ShpFile};

const MAX_SIDE: f32 = 8192.;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

/// A snapshot of one placed object's published appearance. Surfaces are shared
/// with the map, while draw order, depth seeds and lighting remain unchanged.
/// The raster uses the map's opaque background so native RGB565 shadow blends
/// retain the same destination-color semantics.
pub struct ObjectPreviewScene {
    pub(super) visual: VisualScene,
    rect: egui::Rect,
    size: [u32; 2],
}

pub struct ObjectPreviewImage {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}

/// Inputs from the normal structure draw, with only body and shadow art substituted.
#[derive(Clone)]
pub(super) struct HouseBlackoutDraws {
    pub(super) body: Arc<DecodedImage>,
    pub(super) shadow: Option<Arc<DecodedImage>>,
    pub(super) template: BuildingActivityDraws,
}

/// Published building draw context, independent of the supplied body/shadow art.
/// This is a composition template, not an animation clock or lifecycle.
#[derive(Clone)]
pub(super) struct BuildingActivityDraws {
    pub(super) has_pad: bool,
    pub(super) point: [f32; 2],
    pub(super) at: [u16; 2],
    pub(super) level: i16,
    pub(super) lamp_mode: Option<super::LampMode>,
    pub(super) tint: [f32; 3],
    pub(super) ramp: Option<[Color; 16]>,
    pub(super) shape: Option<Arc<ShpFile>>,
    pub(super) foundation: (u16, u16),
    pub(super) move_point: (i32, i32),
    pub(super) adjust: i32,
}

impl HouseBlackoutDraws {
    fn build(&self, visual: &mut VisualScene, owner: u64) -> (Option<Draw>, Draw) {
        self.template
            .build(visual, owner, &self.body, self.shadow.as_ref())
    }
}

impl BuildingActivityDraws {
    fn build(
        &self,
        visual: &mut VisualScene,
        owner: u64,
        body: &Arc<DecodedImage>,
        shadow: Option<&Arc<DecodedImage>>,
    ) -> (Option<Draw>, Draw) {
        let cache = &mut HashMap::new();
        // Structures use the same ground anchor and level for both passes.
        if let Some(shadow) = shadow {
            visual.add_sprite(
                cache,
                shadow,
                self.point,
                self.at,
                self.level,
                None,
                2,
                None,
                [1.; 3],
                None,
                DepthStyle::Flat,
            );
        }
        visual.add_sprite(
            cache,
            body,
            self.point,
            self.at,
            self.level,
            self.lamp_mode,
            2,
            Some(owner),
            self.tint,
            self.ramp.as_ref(),
            DepthStyle::Building {
                shape: self.shape.as_deref(),
                pad_columns: 0,
                foundation: self.foundation,
                move_point: self.move_point,
                adjust: self.adjust,
            },
        );
        let body = visual.draws.pop().expect("body draw was added");
        (visual.draws.pop(), body)
    }
}

impl VisualScene {
    /// Whether this snapshot published a drawable building body for the owner.
    pub fn has_building_activity_pose(&self, owner: u64) -> bool {
        self.building_activities.contains_key(&owner)
    }

    /// Compose supplied body/bib and shadow art with the published building's
    /// anchor, lighting, remap and depth context. Turret passes are retained.
    /// `None` removes the original body shadow; this never changes the map scene.
    pub fn object_preview_building_activity_controlled(
        &self,
        owner: u64,
        sprite: &HouseBlackoutSprite,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ObjectPreviewScene> {
        crate::work::checkpoint(cancelled)?;
        let template = self
            .building_activities
            .get(&owner)
            .with_context(|| tr!(placement.building_activity_pose_unavailable_record))?;
        // Bound caller-provided art before allocating remap/depth surfaces.
        for image in std::iter::once(&sprite.body).chain(sprite.shadow.iter()) {
            validate_activity_image(image)?;
            crate::work::checkpoint(cancelled)?;
        }
        let pose = HouseBlackoutDraws {
            body: Arc::clone(&sprite.body),
            shadow: sprite.shadow.clone(),
            template: template.clone(),
        };
        self.preview_object(owner, Some(&pose), cancelled)
    }

    pub fn has_house_blackout_pose(&self, owner: u64) -> bool {
        self.house_blackouts.contains_key(&owner)
    }

    pub fn object_preview_house_blackout_controlled(
        &self,
        owner: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ObjectPreviewScene> {
        let blackout = self
            .house_blackouts
            .get(&owner)
            .with_context(|| tr!(placement.house_blackout_pose_unavailable_record))?;
        self.preview_object(owner, Some(blackout), cancelled)
    }

    pub fn object_preview_controlled(
        &self,
        owner: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ObjectPreviewScene> {
        self.preview_object(owner, None, cancelled)
    }

    fn preview_object(
        &self,
        owner: u64,
        replacement: Option<&HouseBlackoutDraws>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ObjectPreviewScene> {
        crate::work::checkpoint(cancelled)?;
        ensure!(
            self.owners.contains_key(&owner),
            tr!(placement.object_record_no_longer_present)
        );
        // Shadows intentionally have no picking owner. The map cache records
        // every published pass for the body and separately sorted turret.
        let ranges: Vec<_> = [false, true]
            .into_iter()
            .filter_map(|turret| self.records.get(&(owner, turret)))
            .flat_map(|record| record.passes.iter().cloned())
            .collect();
        ensure!(
            ranges
                .iter()
                .all(|range| range.start <= range.end && range.end <= self.draws.len()),
            tr!(placement.invalid_object_draw_range)
        );
        let mut visual = VisualScene {
            lamps: self.lamps.clone(),
            ..VisualScene::default()
        };
        let alternate = if let Some(pose) = replacement {
            let record = self
                .records
                .get(&(owner, false))
                .with_context(|| tr!(placement.missing_replacement_building_record))?;
            let [_, shadow_pass, body_pass] = &record.passes;
            ensure!(
                !body_pass.is_empty(),
                tr!(placement.missing_replacement_building_draw)
            );
            let (shadow, body) = pose.build(&mut visual, owner);
            let replaced =
                body_pass.start..body_pass.start + 1 + usize::from(pose.template.has_pad);
            Some((shadow_pass.clone(), replaced, shadow, body))
        } else {
            None
        };
        let mut surfaces = HashMap::new();
        for (index, draw) in self.draws.iter().enumerate() {
            if index % 128 == 0 {
                crate::work::checkpoint(cancelled)?;
            }
            if let Some((shadow_range, body_range, shadow, body)) = &alternate {
                if index == shadow_range.start
                    && let Some(shadow) = shadow
                {
                    visual.draws.push(shadow.clone());
                }
                if index == body_range.start {
                    visual.draws.push(body.clone());
                    continue;
                }
                // A yard's read-only cliff correction belongs to the replaced body.
                if shadow_range.contains(&index) || body_range.contains(&index) {
                    continue;
                }
            }
            if draw.owner != Some(owner) && !ranges.iter().any(|range| range.contains(&index)) {
                continue;
            }
            let source = self
                .surfaces
                .get(draw.surface)
                .with_context(|| tr!(placement.invalid_object_surface))?;
            let surface = *surfaces.entry(draw.surface).or_insert_with(|| {
                let slot = visual.surfaces.len();
                visual.surfaces.push(Arc::clone(source));
                slot
            });
            visual.draws.push(Draw {
                surface,
                ..draw.clone()
            });
        }
        ensure!(
            !visual.draws.is_empty(),
            tr!(placement.record_no_published_appearance)
        );
        let mut bounds = egui::Rect::NOTHING;
        for draw in &visual.draws {
            let source = &visual.surfaces[draw.surface];
            validate_surface(source)?;
            ensure!(
                draw.position.iter().all(|value| value.is_finite()),
                tr!(placement.invalid_object_position)
            );
            bounds = bounds.union(egui::Rect::from_min_size(
                draw.position.into(),
                egui::vec2(source.size[0] as f32, source.size[1] as f32),
            ));
        }
        let rect = egui::Rect::from_min_max(bounds.min.floor(), bounds.max.ceil());
        ensure!(
            rect.is_finite()
                && rect.width() > 0.
                && rect.height() > 0.
                && rect.width() <= MAX_SIDE
                && rect.height() <= MAX_SIDE,
            tr!(placement.object_preview_exceeds_8192_pixel_side)
        );
        let size = [rect.width() as u32, rect.height() as u32];
        ensure!(
            u64::from(size[0]) * u64::from(size[1]) <= MAX_PIXELS,
            tr!(placement.object_preview_exceeds_16_megapixel_budget)
        );
        crate::work::checkpoint(cancelled)?;
        Ok(ObjectPreviewScene { visual, rect, size })
    }
}

impl ObjectPreviewScene {
    pub fn bounds(&self) -> egui::Rect {
        self.rect
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn draws(&self) -> &[Draw] {
        &self.visual.draws
    }

    pub fn render_controlled(
        &self,
        mut options: ViewOptions,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ObjectPreviewImage> {
        // Every retained pass belongs to the selected object, including its
        // ground mask and turret passes. Keep object visibility enabled here.
        options.objects = true;
        options.overlays = true;
        options.framework = false;
        let rgba = self
            .visual
            .raster_controlled(self.rect, self.size, options, cancelled)?;
        Ok(ObjectPreviewImage {
            size: self.size,
            rgba,
        })
    }
}

fn validate_surface(surface: &Surface) -> Result<()> {
    let pixels = u64::from(surface.size[0]) * u64::from(surface.size[1]);
    ensure!(
        pixels > 0 && pixels <= MAX_PIXELS,
        tr!(placement.invalid_object_surface_dimensions)
    );
    let pixels = usize::try_from(pixels)?;
    ensure!(
        surface.rgba.len() == pixels * 4 && surface.depth.len() == pixels,
        tr!(placement.invalid_object_surface_buffers)
    );
    ensure!(
        surface.original.is_empty() || surface.original.len() == pixels * 4,
        tr!(placement.invalid_object_remap_buffer)
    );
    Ok(())
}

// Unlike cached map materials, activity art is supplied by the caller.
fn validate_activity_image(image: &DecodedImage) -> Result<()> {
    let pixels = u64::from(image.info.width) * u64::from(image.info.height);
    ensure!(
        image.info.width > 0
            && image.info.height > 0
            && image.info.width <= MAX_SIDE as u32
            && image.info.height <= MAX_SIDE as u32
            && pixels <= MAX_PIXELS,
        tr!(placement.building_activity_image_exceeds_object)
    );
    ensure!(
        image.rgba.len() as u64 == pixels * 4
            && (image.indices.is_empty() || image.indices.len() as u64 == pixels)
            && image
                .model_remap_gain
                .as_ref()
                .is_none_or(|gain| gain.len() as u64 == pixels),
        tr!(placement.invalid_building_activity_image_buffer)
    );
    Ok(())
}
