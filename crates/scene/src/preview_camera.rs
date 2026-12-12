//! Pure Z-up preview-camera mathematics (X forward, Y lateral).
//!
//! Matrices are column-major, right-handed, with wgpu depth in `0..=1`.
//! `orbit` takes this frame's angular delta in radians; `pan` takes screen
//! points (positive Y down). The caller skips rendering a zero-sized viewport.
//! No egui, GPU, resource-loading, or animation state belongs in this module.

use glam::{DMat4, DVec3};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const MIN_LENGTH: f64 = 1.0e-12;
// Enough to fit +/-f32::MAX even at the minimum supported aspect.
const MAX_LENGTH: f64 = 1.0e46;
const PADDING: f64 = 1.1;
const ORBIT_LIMIT: f64 = 89.0 * PI / 180.0;
const DEFAULT_FOV: f32 = 35.0 * std::f32::consts::PI / 180.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds3 {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Bounds3 {
    /// Reject inverted/nonfinite bounds; points and lines are valid.
    pub fn new(min: [f32; 3], max: [f32; 3]) -> Option<Self> {
        let bounds = Self { min, max };
        bounds.is_valid().then_some(bounds)
    }

    pub fn is_valid(self) -> bool {
        (0..3).all(|i| {
            self.min[i].is_finite() && self.max[i].is_finite() && self.min[i] <= self.max[i]
        })
    }

    /// Both operands must be valid. Use `Option<Bounds3>` for an empty scene.
    pub fn union(self, other: Self) -> Option<Self> {
        if !self.is_valid() || !other.is_valid() {
            return None;
        }
        Some(Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        })
    }

    /// Eight corners; X/Y/Z are selected by bits 0/1/2 of the index.
    /// Validate externally constructed bounds before publishing them.
    pub fn corners(self) -> [[f32; 3]; 8] {
        std::array::from_fn(|corner| {
            std::array::from_fn(|axis| {
                if corner & (1 << axis) == 0 {
                    self.min[axis]
                } else {
                    self.max[axis]
                }
            })
        })
    }

    /// Transform all eight corners by an affine column-major pose.
    /// Reject projective/nonfinite matrices and results outside f32 range.
    /// Outward rounding keeps the converted AABB conservative.
    pub fn transformed(self, transform: [[f32; 4]; 4]) -> Option<Self> {
        if !self.is_valid()
            || !transform.iter().flatten().all(|v| v.is_finite())
            || transform[0][3] != 0.0
            || transform[1][3] != 0.0
            || transform[2][3] != 0.0
            || transform[3][3] != 1.0
        {
            return None;
        }
        let matrix = DMat4::from_cols_array_2d(&transform.map(|c| c.map(f64::from)));
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = DVec3::splat(f64::NEG_INFINITY);
        for corner in self.corners() {
            let p = matrix.transform_point3(vec3(corner));
            min = min.min(p);
            max = max.max(p);
        }
        if min.min_element() < -f64::from(f32::MAX) || max.max_element() > f64::from(f32::MAX) {
            return None;
        }
        Self::new(min.to_array().map(round_down), max.to_array().map(round_up))
    }

    pub fn center(self) -> [f32; 3] {
        // Adding f32 endpoints directly can overflow for valid bounds.
        ((vec3(self.min) + vec3(self.max)) * 0.5)
            .to_array()
            .map(|v| v as f32)
    }

    fn epsilon(self) -> f64 {
        let extent = (vec3(self.max) - vec3(self.min)).length();
        let coordinate = vec3(self.min).abs().max(vec3(self.max).abs()).max_element();
        // Include a world-coordinate ULP budget for distant point bounds.
        (extent * 1.0e-5)
            .max(coordinate * f64::from(f32::EPSILON) * 8.0)
            .max(1.0e-9)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Projection {
    #[default]
    Perspective,
    Orthographic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Game,
    Isometric,
    Front,
    Back,
    Left,
    Right,
    Top,
}

/// Angles and FOV are radians. Public UI-editable fields are sanitized on use.
/// Distance/span use f64: fitting finite f32 bounds can exceed f32::MAX.
/// `position()` saturates only its f32 return in that exceptional case;
/// matrix construction keeps the f64 eye.
#[derive(Clone, Debug, PartialEq)]
pub struct OrbitCamera {
    pub target: [f32; 3],
    /// Azimuth around +Z; zero places the eye along +X.
    pub yaw: f32,
    /// Elevation; orbit clamps to +/-89 degrees, Top is exactly +90.
    pub pitch: f32,
    pub distance: f64,
    /// Full vertical orthographic span, not a half-height.
    pub span_y: f64,
    /// Vertical perspective FOV, clamped to 15..75 degrees.
    pub fov_y: f32,
    pub auto_fit: bool,
    projection: Projection,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        let mut camera = Self {
            target: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            distance: 10.0,
            span_y: 20.0 * (f64::from(DEFAULT_FOV) * 0.5).tan(),
            fov_y: DEFAULT_FOV,
            auto_fit: true,
            projection: Projection::Perspective,
        };
        camera.apply_preset(Preset::Game);
        camera
    }
}

impl OrbitCamera {
    pub fn projection(&self) -> Projection {
        self.projection
    }

    /// Fit eight corners at the current orientation, with 10% padding.
    /// Invalid bounds/aspect leave all state untouched. Valid aspect is
    /// clamped to 1e-6..1e6 to bound the GPU numerical operating range.
    /// Explicit Fit re-enables auto_fit; manual operations disable it.
    pub fn fit(&mut self, bounds: Bounds3, aspect: f32) {
        let Some(aspect) = valid_aspect(aspect) else {
            return;
        };
        if !bounds.is_valid() {
            return;
        }
        self.sanitize();
        self.target = bounds.center();
        let (right, up, back) = self.basis();
        let target = vec3(self.target);
        let epsilon = bounds.epsilon();
        let tan_y = (self.fov() * 0.5).tan();
        let mut half_span: f64 = epsilon;
        let mut distance: f64 = epsilon;
        for corner in bounds.corners() {
            let p = vec3(corner) - target;
            let x = right.dot(p).abs();
            let y = up.dot(p).abs();
            let z = back.dot(p);
            half_span = half_span.max(PADDING * y.max(x / aspect));
            distance = distance
                .max(z + PADDING * x / (tan_y * aspect))
                .max(z + PADDING * y / tan_y)
                .max(z + epsilon * 4.0);
        }
        match self.projection {
            Projection::Perspective => {
                self.distance = positive_length(distance, 10.0);
                self.span_y = positive_length(2.0 * self.distance * tan_y, 1.0);
            }
            Projection::Orthographic => {
                self.span_y = positive_length(2.0 * half_span, 1.0);
                let depth = bounds
                    .corners()
                    .into_iter()
                    .map(|p| back.dot(vec3(p) - target))
                    .fold(0.0_f64, f64::max);
                self.distance = positive_length(
                    (self.span_y / (2.0 * tan_y)).max(depth + epsilon * 4.0),
                    10.0,
                );
            }
        }
        self.auto_fit = true;
    }

    /// Add this frame's angular delta in radians, not accumulated drag distance.
    pub fn orbit(&mut self, delta: [f32; 2]) {
        if !delta.iter().all(|v| v.is_finite()) || delta == [0.0; 2] {
            return;
        }
        self.sanitize();
        self.yaw = wrap_angle(f64::from(self.yaw) + f64::from(delta[0])) as f32;
        // Horizontal orbit from Top must not unexpectedly leave the pole.
        if delta[1] != 0.0 {
            self.pitch = (f64::from(self.pitch) + f64::from(delta[1]))
                .clamp(-ORBIT_LIMIT, ORBIT_LIMIT) as f32;
        }
        self.auto_fit = false;
    }

    /// Screen points: right/down drags move the image right/down.
    /// Nonpositive/nonfinite/subnormal viewport heights are a no-op.
    pub fn pan(&mut self, delta: [f32; 2], viewport_height: f32) {
        if !viewport_height.is_normal()
            || viewport_height <= 0.0
            || !delta.iter().all(|v| v.is_finite())
            || delta == [0.0; 2]
        {
            return;
        }
        self.sanitize();
        let (right, up, _) = self.basis();
        let scale = self.visible_span() / f64::from(viewport_height);
        let target =
            vec3(self.target) + (-right * f64::from(delta[0]) + up * f64::from(delta[1])) * scale;
        self.target = target.to_array().map(saturating_f32);
        self.auto_fit = false;
    }

    /// Positive wheel units zoom in; UI normalizes wheel/pinch units first.
    /// Center zoom only; cursor anchoring needs a separate ray-plane policy.
    pub fn zoom(&mut self, scroll: f32) {
        if !scroll.is_finite() || scroll == 0.0 {
            return;
        }
        self.sanitize();
        let factor = (-f64::from(scroll) * 0.1).clamp(-80.0, 80.0).exp();
        match self.projection {
            Projection::Perspective => {
                self.distance = positive_length(self.distance * factor, 10.0)
            }
            Projection::Orthographic => self.span_y = positive_length(self.span_y * factor, 1.0),
        }
        self.auto_fit = false;
    }

    /// Preserve target-plane apparent size, orientation, and target. Off-plane
    /// perspective foreshortening/clipping need not remain identical.
    pub fn set_projection(&mut self, projection: Projection) {
        if self.projection == projection {
            return;
        }
        self.sanitize();
        let diameter_per_distance = 2.0 * (self.fov() * 0.5).tan();
        match projection {
            Projection::Perspective => {
                self.distance = positive_length(self.span_y / diameter_per_distance, 10.0)
            }
            Projection::Orthographic => {
                self.span_y = positive_length(self.distance * diameter_per_distance, 1.0)
            }
        }
        self.projection = projection;
        self.auto_fit = false;
    }

    /// Direction only; preserve scale, projection, and target, without Fit.
    /// Front/Back: eyes on +/-X; Left/Right: -/+Y; Top: +Z.
    pub fn preset(&mut self, preset: Preset) {
        self.sanitize();
        self.apply_preset(preset);
        self.auto_fit = false;
    }

    /// View-projection for `matrix * world_position`.
    /// Invalid aspect falls back to 1; invalid bounds to a unit box around the
    /// sanitized target. This does not mutate state; retain the last valid
    /// frame while minimized. Near/far follow camera-space corner depths.
    /// Homogeneous rescaling prevents f32 overflow without changing NDC.
    /// Huge world offsets still need origin rebasing for pixel-level precision.
    pub fn matrix(&self, aspect: f32, bounds: Bounds3) -> [[f32; 4]; 4] {
        let mut camera = self.clone();
        camera.sanitize();
        let aspect = valid_aspect(aspect).unwrap_or(1.0);
        let bounds = if bounds.is_valid() {
            bounds
        } else {
            Bounds3 {
                min: camera.target.map(|v| saturating_f32(f64::from(v) - 0.5)),
                max: camera.target.map(|v| saturating_f32(f64::from(v) + 0.5)),
            }
        };
        let (right, up, back) = camera.basis();
        let target = vec3(camera.target);
        // Direct translation avoids forming eye = target + tiny distance first.
        let view = DMat4::from_cols_array_2d(&[
            [right.x, up.x, back.x, 0.0],
            [right.y, up.y, back.y, 0.0],
            [right.z, up.z, back.z, 0.0],
            [
                -right.dot(target),
                -up.dot(target),
                -back.dot(target) - camera.distance,
                1.0,
            ],
        ]);
        let mut min_depth = f64::INFINITY;
        let mut max_depth = f64::NEG_INFINITY;
        for corner in bounds.corners() {
            let depth = camera.distance - back.dot(vec3(corner) - target);
            min_depth = min_depth.min(depth);
            max_depth = max_depth.max(depth);
        }
        let epsilon = bounds.epsilon();
        let margin = ((max_depth - min_depth) * 0.05).max(epsilon);
        let near = if min_depth > epsilon {
            (min_depth - margin).max(min_depth * 0.5)
        } else {
            // A clip range cannot make geometry behind the eye visible.
            (max_depth.max(camera.distance) * 1.0e-5).max(epsilon * 0.01)
        };
        let far = (max_depth + margin).max(near * 1.0001).max(near + epsilon);
        let projection = match camera.projection {
            Projection::Perspective => DMat4::perspective_rh(camera.fov(), aspect, near, far),
            Projection::Orthographic => {
                let half_y = camera.span_y * 0.5;
                DMat4::orthographic_rh(
                    -half_y * aspect,
                    half_y * aspect,
                    -half_y,
                    half_y,
                    near,
                    far,
                )
            }
        };
        let columns = (projection * view).to_cols_array_2d();
        let max_element = columns
            .iter()
            .flatten()
            .fold(0.0_f64, |a, b| a.max(b.abs()));
        let scale = if max_element > 1.0e30 {
            1.0e30 / max_element
        } else {
            1.0
        };
        columns.map(|col| col.map(|v| (v * scale) as f32))
    }

    pub fn position(&self) -> [f32; 3] {
        let mut camera = self.clone();
        camera.sanitize();
        let (_, _, back) = camera.basis();
        (vec3(camera.target) + back * camera.distance)
            .to_array()
            .map(saturating_f32)
    }

    fn apply_preset(&mut self, preset: Preset) {
        let (yaw, pitch) = match preset {
            // From the third row of vxl_raster::voxel_camera_view. Baseline
            // direction only, NOT native LUT asymmetry/roll or pixel raster.
            Preset::Game => {
                let back = DVec3::new(
                    f64::from(f32::from_bits(0x3f1c80e9)),
                    -f64::from(f32::from_bits(0x3f1cfc05)),
                    f64::from(f32::from_bits(0x3f000e82)),
                )
                .normalize();
                (back.y.atan2(back.x), back.z.asin())
            }
            Preset::Isometric => (-PI / 4.0, (1.0 / 3.0_f64.sqrt()).asin()),
            Preset::Front => (0.0, 0.0),
            Preset::Back => (PI, 0.0),
            Preset::Left => (-FRAC_PI_2, 0.0),
            Preset::Right => (FRAC_PI_2, 0.0),
            Preset::Top => (0.0, FRAC_PI_2),
        };
        self.yaw = yaw as f32;
        self.pitch = pitch as f32;
    }

    fn sanitize(&mut self) {
        self.target = self.target.map(|v| if v.is_finite() { v } else { 0.0 });
        self.yaw = wrap_angle(finite_or(f64::from(self.yaw), 0.0)) as f32;
        self.pitch = finite_or(f64::from(self.pitch), 0.0).clamp(-FRAC_PI_2, FRAC_PI_2) as f32;
        self.distance = positive_length(self.distance, 10.0);
        self.span_y = positive_length(self.span_y, 1.0);
        self.fov_y = self.fov() as f32;
    }

    fn fov(&self) -> f64 {
        finite_or(f64::from(self.fov_y), f64::from(DEFAULT_FOV))
            .clamp(15.0_f64.to_radians(), 75.0_f64.to_radians())
    }

    fn visible_span(&self) -> f64 {
        match self.projection {
            Projection::Perspective => 2.0 * self.distance * (self.fov() * 0.5).tan(),
            Projection::Orthographic => self.span_y,
        }
    }

    fn basis(&self) -> (DVec3, DVec3, DVec3) {
        let (sy, cy) = f64::from(self.yaw).sin_cos();
        let (sp, cp) = f64::from(self.pitch).clamp(-FRAC_PI_2, FRAC_PI_2).sin_cos();
        let back = DVec3::new(cp * cy, cp * sy, sp);
        let right = DVec3::new(-sy, cy, 0.0);
        // Unlike look_at(Z), orthonormal at both poles. At Top, right +Y/up -X.
        (right, back.cross(right), back)
    }
}

fn vec3(v: [f32; 3]) -> DVec3 {
    DVec3::from_array(v.map(f64::from))
}
fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}
fn positive_length(v: f64, fallback: f64) -> f64 {
    finite_or(v, fallback).clamp(MIN_LENGTH, MAX_LENGTH)
}
fn valid_aspect(v: f32) -> Option<f64> {
    (v.is_finite() && v > 0.0).then(|| f64::from(v).clamp(1.0e-6, 1.0e6))
}
fn wrap_angle(v: f64) -> f64 {
    (v + PI).rem_euclid(TAU) - PI
}
fn saturating_f32(v: f64) -> f32 {
    v.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32
}
// Bit-based next_down avoids requiring a newer Rust MSRV.
fn round_down(v: f64) -> f32 {
    let rounded = v as f32;
    if f64::from(rounded) <= v {
        rounded
    } else if rounded == 0.0 {
        -f32::from_bits(1)
    } else {
        f32::from_bits(if rounded > 0.0 {
            rounded.to_bits() - 1
        } else {
            rounded.to_bits() + 1
        })
    }
}
fn round_up(v: f64) -> f32 {
    -round_down(-v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DVec4, Mat4, Vec3};

    fn bounds() -> Bounds3 {
        Bounds3::new([-3.0, -7.0, -2.0], [9.0, 5.0, 11.0]).unwrap()
    }

    fn ndc(camera: &OrbitCamera, aspect: f32, bounds: Bounds3, point: [f32; 3]) -> DVec3 {
        // Evaluate the actual returned f32 matrix, not a parallel ideal matrix.
        let matrix =
            DMat4::from_cols_array_2d(&camera.matrix(aspect, bounds).map(|col| col.map(f64::from)));
        let clip = matrix * vec3(point).extend(1.0);
        assert!(clip.is_finite(), "nonfinite clip: {clip:?}");
        assert!(clip.w > 0.0, "point behind camera: {clip:?}");
        clip.truncate() / clip.w
    }

    fn assert_fit(camera: &OrbitCamera, aspect: f32, bounds: Bounds3) {
        for corner in bounds.corners() {
            let p = ndc(camera, aspect, bounds, corner);
            assert!(p.x.abs() <= 1.0002, "X clipped: {p:?}");
            assert!(p.y.abs() <= 1.0002, "Y clipped: {p:?}");
            assert!((-0.0002..=1.0002).contains(&p.z), "not wgpu depth: {p:?}");
        }
    }

    fn assert_finite(camera: &OrbitCamera, aspect: f32, bounds: Bounds3) {
        assert!(
            camera
                .matrix(aspect, bounds)
                .iter()
                .flatten()
                .all(|v| v.is_finite())
        );
        assert!(camera.position().iter().all(|v| v.is_finite()));
    }

    #[test]
    fn bounds_reject_nonfinite_and_inverted_but_accept_points() {
        assert!(Bounds3::new([0.0; 3], [0.0; 3]).is_some());
        assert!(Bounds3::new([1.0; 3], [0.0; 3]).is_none());
        assert!(Bounds3::new([f32::NAN, 0.0, 0.0], [1.0; 3]).is_none());
        assert!(Bounds3::new([0.0; 3], [f32::INFINITY; 3]).is_none());
    }

    #[test]
    fn bounds_union_corners_and_center_are_conservative() {
        let a = bounds();
        let b = Bounds3::new([-10.0, 1.0, -20.0], [1.0, 20.0, 0.0]).unwrap();
        let combined = a.union(b).unwrap();
        assert_eq!(combined.min, [-10.0, -7.0, -20.0]);
        assert_eq!(combined.max, [9.0, 20.0, 11.0]);
        assert_eq!(a.center(), [3.0, -1.0, 4.5]);
        assert_eq!(a.corners()[0], a.min);
        assert_eq!(a.corners()[7], a.max);
        let invalid = Bounds3 {
            min: [f32::NAN; 3],
            max: [1.0; 3],
        };
        assert!(combined.union(invalid).is_none());
    }

    #[test]
    fn transformed_bounds_enclose_rotated_sheared_mirrored_corners() {
        let pose = Mat4::from_translation(Vec3::new(20.0, -9.0, 7.0))
            * Mat4::from_rotation_z(0.63)
            * Mat4::from_cols_array_2d(&[
                [-2.0, 0.0, 0.0, 0.0],
                [0.7, 3.0, 0.0, 0.0],
                [0.0, 0.4, 0.5, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]);
        let transformed = bounds().transformed(pose.to_cols_array_2d()).unwrap();
        let pose64 = DMat4::from_cols_array_2d(&pose.to_cols_array_2d().map(|c| c.map(f64::from)));
        for corner in bounds().corners() {
            let p = pose64.transform_point3(vec3(corner));
            assert!(p.cmpge(vec3(transformed.min)).all());
            assert!(p.cmple(vec3(transformed.max)).all());
        }
        let mut camera = OrbitCamera::default();
        camera.fit(transformed, 1.6);
        assert_fit(&camera, 1.6, transformed);
    }

    #[test]
    fn transformed_bounds_reject_invalid_projective_or_overflowing_poses() {
        let mut pose = Mat4::IDENTITY.to_cols_array_2d();
        pose[0][3] = 0.1;
        assert!(bounds().transformed(pose).is_none());
        pose = Mat4::IDENTITY.to_cols_array_2d();
        pose[3][0] = f32::NAN;
        assert!(bounds().transformed(pose).is_none());
        let huge = Bounds3::new([f32::MAX; 3], [f32::MAX; 3]).unwrap();
        assert!(
            huge.transformed(Mat4::from_scale(Vec3::splat(2.0)).to_cols_array_2d())
                .is_none()
        );
    }

    #[test]
    fn perspective_fit_contains_all_eight_corners_in_portrait_and_landscape() {
        for aspect in [1.0e-6, 0.05, 0.5, 1.0, 2.4, 20.0, 1.0e6] {
            let mut camera = OrbitCamera::default();
            camera.orbit([0.317, -0.212]);
            camera.fit(bounds(), aspect);
            assert_fit(&camera, aspect, bounds());
        }
    }

    #[test]
    fn orthographic_fit_contains_all_eight_corners_in_portrait_and_landscape() {
        for aspect in [1.0e-6, 0.05, 0.5, 1.0, 2.4, 20.0, 1.0e6] {
            let mut camera = OrbitCamera::default();
            camera.set_projection(Projection::Orthographic);
            camera.orbit([0.317, -0.212]);
            camera.fit(bounds(), aspect);
            assert_fit(&camera, aspect, bounds());
        }
    }

    #[test]
    fn perspective_fit_accounts_for_near_corners_not_just_a_flat_span() {
        let b = Bounds3::new([-50.0, -10.0, -3.0], [50.0, 10.0, 3.0]).unwrap();
        let mut camera = OrbitCamera::default();
        camera.preset(Preset::Front);
        camera.fit(b, 1.0);
        assert!(camera.distance > 50.0 + 10.0 / (camera.fov() * 0.5).tan());
        assert_fit(&camera, 1.0, b);
    }

    #[test]
    fn degenerate_points_lines_and_planes_fit_both_projections() {
        let cases = [
            Bounds3::new([0.0; 3], [0.0; 3]).unwrap(),
            Bounds3::new([8.0, -3.0, 6.0], [8.0, -3.0, 6.0]).unwrap(),
            Bounds3::new([-10.0, 0.0, 0.0], [10.0, 0.0, 0.0]).unwrap(),
            Bounds3::new([-10.0, -20.0, 0.0], [10.0, 20.0, 0.0]).unwrap(),
        ];
        for projection in [Projection::Perspective, Projection::Orthographic] {
            for b in cases {
                let mut camera = OrbitCamera::default();
                camera.set_projection(projection);
                camera.fit(b, 0.7);
                assert_finite(&camera, 0.7, b);
                assert_fit(&camera, 0.7, b);
            }
        }
    }

    #[test]
    fn finite_extreme_bounds_fit_without_f32_overflow() {
        for scale in [1.0e-30, 1.0e20, 1.0e35, f32::MAX] {
            let b = Bounds3::new([-scale; 3], [scale; 3]).unwrap();
            for projection in [Projection::Perspective, Projection::Orthographic] {
                let mut camera = OrbitCamera::default();
                camera.set_projection(projection);
                camera.fit(b, 0.3);
                assert_finite(&camera, 0.3, b);
                assert_fit(&camera, 0.3, b);
            }
        }
    }

    #[test]
    fn large_offset_and_extreme_point_bounds_remain_finite_and_visible() {
        for b in [
            Bounds3::new([1.0e20, -1.0e20, 1.0e20], [1.1e20, -0.9e20, 1.1e20]).unwrap(),
            Bounds3::new([f32::MAX; 3], [f32::MAX; 3]).unwrap(),
        ] {
            for projection in [Projection::Perspective, Projection::Orthographic] {
                let mut camera = OrbitCamera::default();
                camera.set_projection(projection);
                camera.fit(b, 1.0);
                assert_finite(&camera, 1.0, b);
                assert_fit(&camera, 1.0, b);
            }
        }
    }

    #[test]
    fn projection_switch_preserves_target_plane_screen_size_and_pose() {
        let mut camera = OrbitCamera::default();
        camera.fit(bounds(), 1.7);
        let (right, up, _) = camera.basis();
        let points = [
            camera.target,
            (vec3(camera.target) + right * 2.0)
                .to_array()
                .map(|v| v as f32),
            (vec3(camera.target) + up * 3.0)
                .to_array()
                .map(|v| v as f32),
        ];
        let before = points.map(|p| ndc(&camera, 1.7, bounds(), p));
        let pose = (camera.target, camera.yaw, camera.pitch);
        let distance = camera.distance;
        camera.set_projection(Projection::Orthographic);
        assert_eq!(pose, (camera.target, camera.yaw, camera.pitch));
        for (p, expected) in points.into_iter().zip(before) {
            let actual = ndc(&camera, 1.7, bounds(), p);
            assert!((actual.x - expected.x).abs() < 2.0e-6);
            assert!((actual.y - expected.y).abs() < 2.0e-6);
        }
        camera.set_projection(Projection::Perspective);
        assert!((camera.distance - distance).abs() < distance * 1.0e-12);
    }

    #[test]
    fn top_view_is_exact_stable_and_has_predictable_screen_axes() {
        let mut camera = OrbitCamera::default();
        camera.set_projection(Projection::Orthographic);
        camera.preset(Preset::Top);
        camera.fit(bounds(), 1.0);
        let center = ndc(&camera, 1.0, bounds(), camera.target);
        let plus_x = ndc(
            &camera,
            1.0,
            bounds(),
            (vec3(camera.target) + DVec3::X)
                .to_array()
                .map(|v| v as f32),
        );
        let plus_y = ndc(
            &camera,
            1.0,
            bounds(),
            (vec3(camera.target) + DVec3::Y)
                .to_array()
                .map(|v| v as f32),
        );
        assert!(plus_x.y < center.y);
        assert!(plus_y.x > center.x);
        assert!((plus_x.x - center.x).abs() < 1.0e-6);
        assert_fit(&camera, 1.0, bounds());
        camera.orbit([0.2, 0.0]);
        assert!((f64::from(camera.pitch) - FRAC_PI_2).abs() < 1.0e-6);
        assert_finite(&camera, 1.0, bounds());
    }

    #[test]
    fn axis_presets_point_from_the_documented_world_axes() {
        for (preset, axis) in [
            (Preset::Front, DVec3::X),
            (Preset::Back, -DVec3::X),
            (Preset::Left, -DVec3::Y),
            (Preset::Right, DVec3::Y),
            (Preset::Top, DVec3::Z),
        ] {
            let mut camera = OrbitCamera::default();
            camera.preset(preset);
            camera.fit(bounds(), 1.0);
            let direction = (vec3(camera.position()) - vec3(camera.target)).normalize();
            assert!(direction.dot(axis) > 0.999999);
            assert_fit(&camera, 1.0, bounds());
            let center = ndc(&camera, 1.0, bounds(), camera.target);
            assert!(center.x.abs() < 1.0e-5 && center.y.abs() < 1.0e-5);
        }
    }

    #[test]
    fn game_and_standard_isometric_are_distinct_real_directions() {
        let mut camera = OrbitCamera::default();
        camera.preset(Preset::Game);
        let game_pitch = camera.pitch;
        assert!((game_pitch.to_degrees() - 30.0).abs() < 0.1);
        camera.preset(Preset::Isometric);
        let (_, _, back) = camera.basis();
        assert!((back.x.abs() - back.y.abs()).abs() < 1.0e-6);
        assert!((back.y.abs() - back.z.abs()).abs() < 1.0e-6);
        assert!((camera.pitch - game_pitch).abs() > 0.08);
        camera.fit(bounds(), 1.0);
        assert_fit(&camera, 1.0, bounds());
    }

    #[test]
    fn orbit_is_continuous_incremental_and_clamps_elevation() {
        let mut camera = OrbitCamera::default();
        camera.preset(Preset::Front);
        let initial = camera.matrix(1.0, bounds());
        camera.orbit([0.001, 0.0]);
        assert!((camera.yaw - 0.001).abs() < 1.0e-7);
        assert_ne!(initial, camera.matrix(1.0, bounds()));
        camera.orbit([0.001, 100.0]);
        assert!((camera.yaw - 0.002).abs() < 1.0e-7);
        assert!((f64::from(camera.pitch) - ORBIT_LIMIT).abs() < 1.0e-6);
        camera.orbit([f32::MAX, -f32::MAX]);
        assert!((f64::from(camera.pitch) + ORBIT_LIMIT).abs() < 1.0e-6);
        assert_finite(&camera, 1.0, bounds());
    }

    #[test]
    fn pan_moves_image_by_requested_pixels_in_both_projections() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let mut camera = OrbitCamera::default();
            camera.set_projection(projection);
            camera.fit(bounds(), 2.0);
            let old_target = camera.target;
            let before = ndc(&camera, 2.0, bounds(), old_target);
            camera.pan([25.0, -10.0], 400.0);
            let after = ndc(&camera, 2.0, bounds(), old_target);
            assert!(((after.x - before.x) * 400.0 - 25.0).abs() < 1.0e-3);
            assert!((-(after.y - before.y) * 200.0 + 10.0).abs() < 1.0e-3);
        }
    }

    #[test]
    fn zoom_changes_real_projection_scale_exponentially_and_is_reversible() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let mut camera = OrbitCamera::default();
            camera.preset(Preset::Front);
            camera.set_projection(projection);
            camera.fit(bounds(), 1.0);
            let point = (vec3(camera.target) + DVec3::Y)
                .to_array()
                .map(|v| v as f32);
            let before = ndc(&camera, 1.0, bounds(), point).x;
            camera.zoom(2.0);
            let after = ndc(&camera, 1.0, bounds(), point).x;
            assert!((after / before - 0.2_f64.exp()).abs() < 1.0e-5);
            camera.zoom(-2.0);
            assert!((ndc(&camera, 1.0, bounds(), point).x - before).abs() < 1.0e-6);
            camera.zoom(f32::MAX);
            assert_finite(&camera, 1.0, bounds());
            camera.zoom(-f32::MAX);
            assert_finite(&camera, 1.0, bounds());
        }
    }

    #[test]
    fn invalid_viewport_bounds_and_input_do_not_mutate_state() {
        let mut camera = OrbitCamera::default();
        let before = camera.clone();
        for height in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::from_bits(1)] {
            camera.pan([10.0, 20.0], height);
        }
        for aspect in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            camera.fit(bounds(), aspect);
            assert_finite(&camera, aspect, bounds());
        }
        camera.fit(
            Bounds3 {
                min: [1.0; 3],
                max: [0.0; 3],
            },
            1.0,
        );
        camera.pan([f32::NAN, 0.0], 100.0);
        camera.orbit([0.0, f32::INFINITY]);
        camera.zoom(f32::NAN);
        assert_eq!(camera, before);
    }

    #[test]
    fn corrupted_public_fields_have_finite_read_only_fallbacks() {
        let camera = OrbitCamera {
            target: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
            yaw: f32::NAN,
            pitch: f32::INFINITY,
            distance: f64::INFINITY,
            span_y: -1.0,
            fov_y: f32::NAN,
            ..OrbitCamera::default()
        };
        let invalid = Bounds3 {
            min: [f32::NAN; 3],
            max: [0.0; 3],
        };
        assert_finite(&camera, f32::NAN, invalid);
        assert!(camera.target[0].is_nan());
        for fov in [-10.0, 0.0, f32::MAX] {
            let mut camera = OrbitCamera {
                fov_y: fov,
                ..OrbitCamera::default()
            };
            camera.fit(bounds(), 1.0);
            assert_fit(&camera, 1.0, bounds());
        }
    }

    #[test]
    fn wgpu_depth_is_zero_at_near_one_at_far_for_both_projections() {
        let b = Bounds3::new([-2.0, -1.0, -1.0], [2.0, 1.0, 1.0]).unwrap();
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let mut camera = OrbitCamera::default();
            camera.preset(Preset::Front);
            camera.set_projection(projection);
            camera.fit(b, 1.0);
            // Range: [d-2-.2, d+2+.2], margin = 5% of 4.
            let near = ndc(&camera, 1.0, b, [2.2, 0.0, 0.0]);
            let far = ndc(&camera, 1.0, b, [-2.2, 0.0, 0.0]);
            assert!(near.z.abs() < 2.0e-5, "near: {near:?}");
            assert!((far.z - 1.0).abs() < 2.0e-5, "far: {far:?}");
            assert!(
                ndc(&camera, 1.0, b, [2.0, 0.0, 0.0]).z < ndc(&camera, 1.0, b, [-2.0, 0.0, 0.0]).z
            );
        }
    }

    #[test]
    fn column_major_matrix_is_glam_compatible_and_perspective_w_is_depth() {
        let mut camera = OrbitCamera::default();
        camera.preset(Preset::Front);
        camera.fit(bounds(), 1.0);
        let matrix = Mat4::from_cols_array_2d(&camera.matrix(1.0, bounds()));
        let center = matrix * Vec3::from_array(camera.target).extend(1.0);
        assert!((f64::from(center.w) - camera.distance).abs() < 1.0e-4);
        let further = matrix * (Vec3::from_array(camera.target) - Vec3::X).extend(1.0);
        assert!(further.w > center.w);
        camera.set_projection(Projection::Orthographic);
        let ortho =
            DMat4::from_cols_array_2d(&camera.matrix(1.0, bounds()).map(|c| c.map(f64::from)));
        assert!(((ortho * DVec4::new(0.0, 0.0, 0.0, 1.0)).w - 1.0).abs() < 1.0e-7);
    }

    #[test]
    fn fit_and_manual_operations_have_explicit_auto_fit_policy() {
        let mut camera = OrbitCamera::default();
        assert!(camera.auto_fit);
        camera.orbit([0.1, 0.0]);
        assert!(!camera.auto_fit);
        camera.fit(bounds(), 1.0);
        assert!(camera.auto_fit);
        camera.pan([1.0, 0.0], 100.0);
        assert!(!camera.auto_fit);
        camera.fit(bounds(), 1.0);
        camera.zoom(1.0);
        assert!(!camera.auto_fit);
        camera.fit(bounds(), 1.0);
        camera.preset(Preset::Top);
        assert!(!camera.auto_fit);
        camera.fit(bounds(), 1.0);
        camera.set_projection(Projection::Orthographic);
        assert!(!camera.auto_fit);
    }
}
