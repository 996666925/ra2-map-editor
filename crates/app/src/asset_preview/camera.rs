//! Preview coordinates: image pixels -> egui points, relative to viewport center.
//!
//! Call `view` before handling pointer input (and again afterwards to draw).
//! Resource identity changes should call `reset_fit`; frame changes may preserve
//! the camera when all frames use the same full canvas.
use eframe::egui::Vec2;

// Wide enough for large assets and high-DPI 1:1, but bounded against runaway input.
const MIN_ZOOM: f32 = 1.0e-6;
const MAX_ZOOM: f32 = 1.0e6;
const MAX_PAN: f64 = 1.0e9;
const FIT_MARGIN: f32 = 16.0;

pub(super) struct Camera {
    zoom: f32,
    pan: Vec2,
    fit: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
            fit: true,
        }
    }
}

impl Camera {
    /// Resume automatic fit. The next valid `view` computes its scale.
    pub fn reset_fit(&mut self) {
        self.fit = true;
        self.pan = Vec2::ZERO;
    }

    /// One source pixel per physical screen pixel, centered, in manual mode.
    /// Invalid DPI is ignored rather than corrupting the previous view.
    pub fn one_to_one(&mut self, pixels_per_point: f32) {
        if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
            self.zoom = bounded_zoom(1.0 / f64::from(pixels_per_point));
            self.pan = Vec2::ZERO;
            self.fit = false;
        }
    }

    /// Return (egui points per source pixel, offset from viewport center).
    /// Fit follows every valid resize; manual views preserve scale and offset.
    /// Zero/negative/non-finite layout sizes leave the last valid state intact.
    pub fn view(&mut self, viewport: Vec2, image: Vec2) -> (f32, Vec2) {
        if self.fit && positive_size(viewport) && positive_size(image) {
            // On tiny panels reduce the margin, never invent space outside them.
            let inner = (viewport - Vec2::splat(2.0 * FIT_MARGIN))
                .max(Vec2::splat(1.0))
                .min(viewport);
            self.zoom = bounded_zoom(
                (f64::from(inner.x) / f64::from(image.x))
                    .min(f64::from(inner.y) / f64::from(image.y)),
            );
            self.pan = Vec2::ZERO;
        }
        (self.zoom, self.pan)
    }

    /// Add this frame's pointer delta in egui points, not a total drag distance.
    /// Zero deltas do not disable automatic fit.
    pub fn pan(&mut self, delta: Vec2) {
        if !finite(delta) || delta == Vec2::ZERO {
            return;
        }
        self.pan = bounded_pan(
            f64::from(self.pan.x) + f64::from(delta.x),
            f64::from(self.pan.y) + f64::from(delta.y),
        );
        self.fit = false;
    }

    /// Zoom around a pointer offset from viewport center, in egui points.
    /// Anchor using the actual bounded ratio, not the requested input factor.
    pub fn zoom_at(&mut self, factor: f32, from_center: Vec2) {
        if !factor.is_finite() || factor <= 0.0 || !finite(from_center) {
            return;
        }
        let next = bounded_zoom(f64::from(self.zoom) * f64::from(factor));
        if next == self.zoom {
            return;
        }
        let ratio = f64::from(next) / f64::from(self.zoom);
        let anchor_x = f64::from(from_center.x);
        let anchor_y = f64::from(from_center.y);
        self.pan = bounded_pan(
            anchor_x - (anchor_x - f64::from(self.pan.x)) * ratio,
            anchor_y - (anchor_y - f64::from(self.pan.y)) * ratio,
        );
        self.zoom = next;
        self.fit = false;
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }
}

fn finite(value: Vec2) -> bool {
    value.x.is_finite() && value.y.is_finite()
}

fn positive_size(value: Vec2) -> bool {
    finite(value) && value.x > 0.0 && value.y > 0.0
}

fn bounded_zoom(value: f64) -> f32 {
    value.clamp(f64::from(MIN_ZOOM), f64::from(MAX_ZOOM)) as f32
}

fn bounded_pan(x: f64, y: f64) -> Vec2 {
    Vec2::new(
        x.clamp(-MAX_PAN, MAX_PAN) as f32,
        y.clamp(-MAX_PAN, MAX_PAN) as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f32, expected: f32) {
        let tolerance = expected.abs().max(1.0) * 2.0e-5;
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} != {expected}"
        );
    }

    fn close_vec(actual: Vec2, expected: Vec2) {
        close(actual.x, expected.x);
        close(actual.y, expected.y);
    }

    #[test]
    fn first_view_fits_both_axes_with_margin_and_centers() {
        let mut camera = Camera::default();
        let (zoom, pan) = camera.view(Vec2::new(432.0, 232.0), Vec2::new(100.0, 100.0));
        close(zoom, 2.0);
        assert_eq!(pan, Vec2::ZERO);
        close(
            camera
                .view(Vec2::new(132.0, 432.0), Vec2::new(200.0, 10.0))
                .0,
            0.5,
        );
    }

    #[test]
    fn fit_tracks_resize_and_image_size_until_manual_input() {
        let mut camera = Camera::default();
        close(camera.view(Vec2::splat(232.0), Vec2::splat(100.0)).0, 2.0);
        camera.pan(Vec2::ZERO);
        camera.zoom_at(1.0, Vec2::ZERO);
        close(camera.view(Vec2::splat(432.0), Vec2::splat(100.0)).0, 4.0);
        close(camera.view(Vec2::splat(432.0), Vec2::splat(200.0)).0, 2.0);
    }

    #[test]
    fn manual_pan_is_incremental_and_survives_resize() {
        let mut camera = Camera::default();
        camera.view(Vec2::splat(232.0), Vec2::splat(100.0));
        camera.pan(Vec2::new(10.0, -8.0));
        camera.pan(Vec2::new(3.0, 2.0));
        let (zoom, pan) = camera.view(Vec2::splat(900.0), Vec2::splat(200.0));
        close(zoom, 2.0);
        assert_eq!(pan, Vec2::new(13.0, -6.0));
        camera.reset_fit();
        let (zoom, pan) = camera.view(Vec2::splat(432.0), Vec2::splat(100.0));
        close(zoom, 4.0);
        assert_eq!(pan, Vec2::ZERO);
    }

    #[test]
    fn one_to_one_uses_physical_pixels_and_stays_manual() {
        for dpi in [0.5, 1.0, 1.25, 1.5, 2.0, 16.0] {
            let mut camera = Camera::default();
            camera.pan(Vec2::splat(50.0));
            camera.one_to_one(dpi);
            let (zoom, pan) = camera.view(Vec2::splat(200.0), Vec2::splat(100.0));
            close(zoom * dpi, 1.0);
            assert_eq!(pan, Vec2::ZERO);
            camera.zoom_at(1.0, Vec2::ZERO);
            close(camera.zoom() * dpi, 1.0);
        }
    }

    #[test]
    fn zoom_preserves_pointer_anchor_and_manual_mode_on_resize() {
        let mut camera = Camera::default();
        camera.one_to_one(1.5);
        camera.pan(Vec2::new(20.0, -30.0));
        let anchor = Vec2::new(81.0, -57.0);
        let before = camera.view(Vec2::splat(400.0), Vec2::splat(100.0));
        let image_point = (anchor - before.1) / before.0;
        camera.zoom_at(2.5, anchor);
        let after = camera.view(Vec2::splat(800.0), Vec2::splat(100.0));
        close_vec((anchor - after.1) / after.0, image_point);
        close(after.0, before.0 * 2.5);
        camera.zoom_at(0.4, anchor);
        close_vec(camera.pan, before.1);
        close(camera.zoom(), before.0);
    }

    #[test]
    fn clamped_zoom_uses_actual_ratio_without_drifting_at_limit() {
        let mut camera = Camera::default();
        camera.one_to_one(1.0);
        let anchor = Vec2::new(0.01, -0.02);
        let image_point = anchor;
        camera.zoom_at(f32::MAX, anchor);
        close(camera.zoom(), MAX_ZOOM);
        close_vec((anchor - camera.pan) / camera.zoom(), image_point);
        let pan = camera.pan;
        for _ in 0..10 {
            camera.zoom_at(2.0, anchor);
        }
        assert_eq!(camera.pan, pan);
        camera.zoom_at(f32::MIN_POSITIVE, anchor);
        close(camera.zoom(), MIN_ZOOM);
        assert!(finite(camera.pan));
    }

    #[test]
    fn invalid_inputs_leave_state_and_fit_mode_intact() {
        let mut camera = Camera::default();
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
            camera.one_to_one(value);
            camera.zoom_at(value, Vec2::ZERO);
        }
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            camera.pan(Vec2::new(2.0, value));
            camera.zoom_at(2.0, Vec2::new(value, 0.0));
        }
        assert_eq!(camera.zoom(), 1.0);
        assert_eq!(camera.pan, Vec2::ZERO);
        assert!(camera.fit);
        close(camera.view(Vec2::splat(232.0), Vec2::splat(100.0)).0, 2.0);
    }

    #[test]
    fn invalid_layout_defers_fit_without_losing_manual_view() {
        let mut camera = Camera::default();
        for size in [
            Vec2::ZERO,
            Vec2::new(-1.0, 2.0),
            Vec2::splat(f32::NAN),
            Vec2::splat(f32::INFINITY),
        ] {
            assert_eq!(camera.view(size, Vec2::splat(10.0)), (1.0, Vec2::ZERO));
            assert_eq!(camera.view(Vec2::splat(10.0), size), (1.0, Vec2::ZERO));
        }
        close(camera.view(Vec2::splat(132.0), Vec2::splat(100.0)).0, 1.0);
        camera.pan(Vec2::new(3.0, 4.0));
        assert_eq!(
            camera.view(Vec2::ZERO, Vec2::ZERO),
            (1.0, Vec2::new(3.0, 4.0))
        );
        camera.reset_fit();
        camera.view(Vec2::ZERO, Vec2::ZERO);
        close(camera.view(Vec2::splat(232.0), Vec2::splat(100.0)).0, 2.0);
    }

    #[test]
    fn tiny_viewport_reduces_margin_instead_of_extending_panel() {
        let mut camera = Camera::default();
        for viewport in [Vec2::splat(0.5), Vec2::new(10.0, 20.0)] {
            let image = Vec2::new(100.0, 50.0);
            let (zoom, pan) = camera.view(viewport, image);
            assert!(image.x * zoom <= viewport.x);
            assert!(image.y * zoom <= viewport.y);
            assert_eq!(pan, Vec2::ZERO);
        }
    }

    #[test]
    fn huge_input_stays_finite_and_can_be_reset() {
        let mut camera = Camera::default();
        for _ in 0..20 {
            camera.pan(Vec2::new(f32::MAX, -f32::MAX));
            camera.zoom_at(f32::MAX, Vec2::splat(f32::MAX));
            let (zoom, pan) = camera.view(Vec2::splat(f32::MAX), Vec2::splat(f32::MIN_POSITIVE));
            assert!(zoom.is_finite() && (MIN_ZOOM..=MAX_ZOOM).contains(&zoom));
            assert!(finite(pan));
            assert!(pan.x.abs() <= MAX_PAN as f32 && pan.y.abs() <= MAX_PAN as f32);
        }
        camera.reset_fit();
        assert_eq!(
            camera.view(Vec2::splat(132.0), Vec2::splat(100.0)),
            (1.0, Vec2::ZERO)
        );
    }

    #[test]
    fn fit_large_assets_is_not_limited_to_old_ten_percent_minimum() {
        let mut camera = Camera::default();
        let (zoom, _) = camera.view(Vec2::splat(232.0), Vec2::splat(100_000.0));
        close(zoom, 0.002);
    }
    #[test]
    fn supported_asset_and_viewport_sizes_always_fit_inside_panel() {
        for width in [1.0, 16.0, 33.0, 320.0, 4096.0] {
            for height in [1.0, 16.0, 33.0, 320.0, 4096.0] {
                for image in [
                    Vec2::splat(1.0),
                    Vec2::new(8192.0, 1.0),
                    Vec2::new(1.0, 8192.0),
                    Vec2::splat(65_535.0),
                ] {
                    let mut camera = Camera::default();
                    let (zoom, pan) = camera.view(Vec2::new(width, height), image);
                    assert!(zoom.is_finite() && zoom > 0.0);
                    assert_eq!(pan, Vec2::ZERO);
                    assert!(image.x * zoom <= width + 0.001);
                    assert!(image.y * zoom <= height + 0.001);
                }
            }
        }
    }

    #[test]
    fn invalid_events_do_not_disturb_an_existing_manual_view() {
        let mut camera = Camera::default();
        camera.one_to_one(2.0);
        camera.pan(Vec2::new(-40.0, 31.0));
        let before = camera.view(Vec2::splat(400.0), Vec2::splat(100.0));
        camera.one_to_one(f32::NAN);
        camera.zoom_at(0.0, Vec2::ZERO);
        camera.zoom_at(2.0, Vec2::splat(f32::INFINITY));
        camera.pan(Vec2::splat(f32::NAN));
        assert_eq!(camera.view(Vec2::splat(800.0), Vec2::splat(100.0)), before);
        assert!(!camera.fit);
    }

    #[test]
    fn tiny_or_huge_positive_dpi_is_bounded() {
        let mut camera = Camera::default();
        camera.one_to_one(f32::from_bits(1));
        assert_eq!(camera.zoom(), MAX_ZOOM);
        camera.one_to_one(f32::MAX);
        assert_eq!(camera.zoom(), MIN_ZOOM);
    }

    #[test]
    fn repeated_zoom_keeps_same_image_pixel_at_pointer() {
        let mut camera = Camera::default();
        camera.one_to_one(1.25);
        camera.pan(Vec2::new(13.0, -27.0));
        let pointer = Vec2::new(-63.0, 111.0);
        let point = (pointer - camera.pan) / camera.zoom();
        for _ in 0..100 {
            camera.zoom_at(1.1, pointer);
            close_vec((pointer - camera.pan) / camera.zoom(), point);
            camera.zoom_at(1.0 / 1.1, pointer);
            close_vec((pointer - camera.pan) / camera.zoom(), point);
        }
    }
}
