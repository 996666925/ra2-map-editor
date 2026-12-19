//! Static Rules-bound VXL pages inserted into the published map's native slots.
//! CPU-only: no GPU renderer or nested preview worker is retained by this job.
use super::*;
use ra2_map_assets::preview::{
    PreviewLimits,
    scene3d::{self, AircraftRasterPage3d, RasterSelection3d},
};

#[derive(Clone, Debug, PartialEq)]
pub(in crate::asset_preview) struct Key {
    visual: usize,
    baseline: usize,
    catalog: usize,
    placement: AircraftPlacement,
    source: PreviewSource,
    request: RasterSelection3d,
    rules_id: String,
}

pub(super) fn key(browser: &Browser) -> Option<Key> {
    if !browser.native3d.enabled || !browser.native3d.aircraft || browser.request_id.is_some() {
        return None;
    }
    let scene = browser.current_scene()?;
    scene.terrain.as_ref()?;
    let objects = browser.current_objects()?;
    let aircraft = browser.aircraft_view.as_ref()?;
    let placement = aircraft.placement?;
    let mut request = browser.native_aircraft_request().ok()?.request;
    // Context always includes both pages, independently of the inspection tab.
    request.aircraft.as_mut()?.shadow_only = false;
    Some(Key {
        visual: Arc::as_ptr(&scene.visual) as usize,
        baseline: Arc::as_ptr(&scene.baseline) as usize,
        catalog: Arc::as_ptr(&objects.catalog) as usize,
        placement,
        source: browser.source.clone()?,
        request,
        rules_id: aircraft.id.clone(),
    })
}

struct Input {
    key: Key,
    visual: Arc<VisualScene>,
    terrain: Arc<ResolvedTerrainGrid>,
    baseline: Arc<Baseline>,
    catalog: Arc<Catalog>,
    sample: PlacementSample,
}

pub(super) fn job(browser: &Browser, key: Key) -> Result<super::super::context_worker::Render> {
    let scene = browser
        .current_scene()
        .context(tr!(model.published_vxl_map_unavailable))?;
    let input = Input {
        key,
        visual: scene.visual.clone(),
        terrain: scene
            .terrain
            .clone()
            .context(tr!(model.resolved_vxl_terrain_unavailable))?,
        baseline: scene.baseline.clone(),
        catalog: browser
            .current_objects()
            .context(tr!(model.published_vxl_rules_unavailable))?
            .catalog
            .clone(),
        sample: browser
            .aircraft_placement_sample()
            .context(tr!(model.vxl_map_placement_unavailable))??,
    };
    Ok(Box::new(move |cancelled| render(input, cancelled)))
}

fn anchored(page: &AircraftRasterPage3d, anchor: [f32; 2]) -> Result<Option<egui::Rect>> {
    if page.metadata.empty {
        return Ok(None);
    }
    let [width, height] = page.canvas;
    ensure!(
        page.image.width == width && page.image.height == height,
        tr!(model.vxl_native_page_canvas_differs_pixels)
    );
    ensure!(
        width > 0 && height > 0 && width <= 4096 && height <= 4096,
        tr!(model.vxl_native_page_exceeds_context_dimensions)
    );
    let min = [
        anchor[0] + page.metadata.offset[0] as f32,
        anchor[1] + page.metadata.offset[1] as f32,
    ];
    ensure!(
        min.iter().all(|v| v.is_finite() && v.abs() < 1.0e7),
        tr!(model.vxl_native_page_invalid_map_coordinates)
    );
    Ok(Some(egui::Rect::from_min_size(
        egui::pos2(min[0].round(), min[1].round()),
        egui::vec2(width as f32, height as f32),
    )))
}

fn sprite(
    page: AircraftRasterPage3d,
    anchor: [f32; 2],
    input: &Input,
    shadow: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<ContextSprite>> {
    let Some(rect) = anchored(&page, anchor)? else {
        return Ok(None);
    };
    let z = if shadow {
        input
            .sample
            .shadow_z
            .context(tr!(model.vxl_shadow_world_z_unavailable))?
    } else {
        input.sample.xyz[2]
    };
    let adjustment = aircraft_depth_adjust(
        &input.catalog,
        &input.baseline,
        &input.terrain,
        &input.key.rules_id,
        &input.sample,
        input.key.placement,
        z,
    );
    // Native VXL bounds are already the complete depth seed rectangle. Do not
    // alpha-tighten the image or use the rasterizer's internal model Z buffer.
    context_sprite(
        ReadbackImage3d {
            size: page.canvas,
            rgba: page.image.rgba,
        },
        SpriteLocation {
            position: [rect.min.x, rect.min.y],
            depth_top: rect.min.y,
            depth_height: page.canvas[1] as i32,
        },
        [input.sample.xyz[0], input.sample.xyz[1]],
        adjustment,
        input.key.placement.owner,
        shadow,
        cancelled,
    )
    .map(Some)
}

fn render(input: Input, cancelled: &dyn Fn() -> bool) -> Result<Rendered> {
    ensure!(!cancelled(), tr!(model.vxl_map_context_cancelled));
    let pages = scene3d::load_aircraft_raster_pages(
        &input.key.source,
        &input.key.request,
        PreviewLimits::default(),
        cancelled,
    )?;
    let mut bounds = egui::Rect::from_center_size(
        egui::pos2(input.sample.body_anchor[0], input.sample.body_anchor[1]),
        egui::vec2(640., 400.),
    );
    if let Some(rect) = anchored(&pages.body, input.sample.body_anchor)? {
        bounds = bounds.union(rect.expand(80.));
    }
    if !pages.shadow.metadata.empty {
        let anchor = input
            .sample
            .shadow_anchor
            .context(tr!(model.vxl_shadow_anchor_unavailable))?;
        if let Some(rect) = anchored(&pages.shadow, anchor)? {
            bounds = bounds.union(rect.expand(80.));
        }
    }
    bounds = egui::Rect::from_min_max(bounds.min.floor(), bounds.max.ceil());
    ensure!(
        bounds.width() <= 4096.
            && bounds.height() <= 4096.
            && bounds.width() * bounds.height() <= 4. * 1024. * 1024.,
        tr!(model.vxl_map_context_exceeds_4096_pixels)
    );
    let snapshot =
        input
            .visual
            .aircraft_context_controlled(input.key.placement.owner, bounds, cancelled)?;
    let body = sprite(
        pages.body,
        input.sample.body_anchor,
        &input,
        false,
        cancelled,
    )?;
    let shadow = if pages.shadow.metadata.empty {
        None
    } else {
        Some(
            sprite(
                pages.shadow,
                input
                    .sample
                    .shadow_anchor
                    .context(tr!(model.vxl_shadow_anchor_unavailable))?,
                &input,
                true,
                cancelled,
            )?
            .context(tr!(model.nonempty_vxl_shadow_page_disappeared))?,
        )
    };
    ensure!(!cancelled(), tr!(model.vxl_map_context_cancelled));
    let draw_count = snapshot.commands().len();
    let image = snapshot.raster_controlled(body, shadow, ViewOptions::default(), cancelled)?;
    Ok(Rendered {
        image,
        bounds,
        draw_count,
    })
}

#[cfg(test)]
#[path = "voxel_context_tests.rs"]
mod tests;
