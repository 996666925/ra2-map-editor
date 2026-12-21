//! Keep the static projection on the GPU while a zoomed-out canvas moves.
//! Markers and tools are still painted by egui using the actual camera.
use super::*;
use egui::{Rect, Vec2};
use ra2_map_scene::visual::ViewOptions;

// Rect::from_center_size can lose a few ulps at large world coordinates.
const EXTENT_EPSILON: f32 = 0.01;

#[derive(Default)]
pub(super) struct Cache {
    image: Option<Image>,
    crop: Option<[i32; 4]>,
}

struct Image {
    extent: Vec2,
    target: Arc<Target>,
}

impl Draw {
    pub(super) fn update_crop(&self, queue: &wgpu::Queue) {
        let mut cache = self.target.pan.lock().unwrap();
        if cache.crop != self.crop {
            // The default zero uniform displays the whole target. Reset it on
            // release even when the camera returns to the initial position.
            queue.write_buffer(
                &self.target.crop,
                0,
                bytemuck::cast_slice(&self.crop.unwrap_or_default()),
            );
            cache.crop = self.crop;
        }
        if cache
            .image
            .as_ref()
            .is_some_and(|i| (i.extent - self.world.size()).abs().max_elem() >= EXTENT_EPSILON)
        {
            cache.image = None;
        }
    }
}

impl TerrainGpu {
    pub fn pan_callback(
        self: &Arc<Self>,
        device: &wgpu::Device,
        rect: Rect,
        target: Arc<Target>,
        world: Rect,
        options: ViewOptions,
    ) -> egui::PaintCallback {
        let draw = self.pan_draw(device, target, world, options);
        egui_wgpu::Callback::new_paint_callback(rect, draw)
    }

    pub(super) fn pan_draw(
        self: &Arc<Self>,
        device: &wgpu::Device,
        target: Arc<Target>,
        world: Rect,
        options: ViewOptions,
    ) -> Draw {
        self.cached_pan_draw(device, &target, world, options)
            .unwrap_or_else(|| Draw {
                gpu: self.clone(),
                target,
                world,
                options,
                transparent: false,
                preview: None,
                crop: None,
            })
    }

    fn cached_pan_draw(
        self: &Arc<Self>,
        device: &wgpu::Device,
        viewport: &Arc<Target>,
        world: Rect,
        options: ViewOptions,
    ) -> Option<Draw> {
        const MIN_VISIBLE: usize = 48 * 1024;
        let bounds = self.world.bounds()?;
        let last = {
            let cache = viewport.world_cache.lock().unwrap();
            if cache.stats.visible_instances < MIN_VISIBLE {
                return None;
            }
            cache.opaque_view()?
        };
        // A wheel event during a drag must first establish the new pixel grid.
        if (last.size() - world.size()).abs().max_elem() >= EXTENT_EPSILON {
            return None;
        }
        let [w, h] = viewport.size;
        let pixel = last.size() / Vec2::new(w as f32, h as f32);
        let (target, source) = if last.contains_rect(bounds) {
            // Fit view already has the whole image. No additional GPU allocation.
            (viewport.clone(), last)
        } else {
            let mut cache = viewport.pan.lock().unwrap();
            if cache.image.is_none() {
                let projected = (bounds.size() / pixel).ceil() + Vec2::splat(1.);
                // One extra projection per viewport, at most 72 MiB for its
                // color, depth and packed-blit attachments together.
                if projected.x * projected.y > (6 * 1024 * 1024) as f32
                    || projected.max_elem() > device.limits().max_texture_dimension_2d as f32
                {
                    return None;
                }
                let size = [projected.x as u32, projected.y as u32];
                cache.image = Some(Image {
                    extent: last.size(),
                    target: self.target(device, size),
                });
            }
            // A fractional release changes the pixel grid for the next drag.
            // Reuse the allocation, but align it to the last exact viewport.
            let target = cache.image.as_ref()?.target.clone();
            let origin = last.min + ((bounds.min - last.min) / pixel).floor() * pixel;
            let size = Vec2::new(target.size[0] as f32, target.size[1] as f32);
            (target, Rect::from_min_size(origin, size * pixel))
        };
        let offset = ((world.min - source.min) / pixel).round().clamp(
            -Vec2::new(w as f32, h as f32),
            Vec2::new(target.size[0] as f32, target.size[1] as f32),
        );
        Some(Draw {
            gpu: self.clone(),
            options,
            target,
            world: source,
            transparent: false,
            crop: Some([offset.x as i32, offset.y as i32, w as i32, h as i32]),
            preview: None,
        })
    }
}
