use std::ops::{Add, Mul, Sub};
pub const VOXEL_EDGE_LENGTH: f64 = 1.0 / 16.0;
pub const EARTH_MEAN_RADIUS: f64 = 6_371_000.0;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3d {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}
impl Vec3d {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    pub fn length(self) -> f64 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }
    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }
}
impl Add for Vec3d {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self::new(self.x + b.x, self.y + b.y, self.z + b.z)
    }
}
impl Sub for Vec3d {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self::new(self.x - b.x, self.y - b.y, self.z - b.z)
    }
}
impl Mul<f64> for Vec3d {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        Self::new(self.x * b, self.y * b, self.z * b)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HorizontalAnchor {
    pub x: f64,
    pub z: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct LogicalBounds {
    pub minimum: Vec3d,
    pub maximum: Vec3d,
}
#[derive(Clone, Copy, Debug)]
pub struct CurvedBounds {
    pub minimum: Vec3d,
    pub maximum: Vec3d,
}
#[derive(Clone, Copy, Debug)]
pub struct TangentFrame {
    pub centre: Vec3d,
    pub x_axis: Vec3d,
    pub y_axis: Vec3d,
    pub z_axis: Vec3d,
}
#[derive(Clone, Copy)]
struct HorizontalMapping {
    radius: f64,
    x: f64,
    z: f64,
    sine: f64,
    cosine: f64,
    sag: f64,
    at_anchor: bool,
}
impl HorizontalMapping {
    fn new(radius: f64, x: f64, z: f64, distance: f64) -> Self {
        let at_anchor = distance == 0.0;
        let theta = distance / radius;
        let (sine, cosine) = theta.sin_cos();
        Self {
            radius,
            x: if at_anchor { 0.0 } else { x / distance },
            z: if at_anchor { 0.0 } else { z / distance },
            sine,
            cosine,
            sag: -2.0 * radius * (theta * 0.5).sin().powi(2),
            at_anchor,
        }
    }
    fn at_elevation(self, elevation: f64) -> Vec3d {
        if self.at_anchor {
            return Vec3d::new(0.0, elevation, 0.0);
        }
        let horizontal = (self.radius + elevation) * self.sine;
        Vec3d::new(
            self.x * horizontal,
            self.sag + elevation * self.cosine,
            self.z * horizontal,
        )
    }
}
#[derive(Clone, Copy)]
pub(crate) struct HorizontalTangentFrame {
    mapping: HorizontalMapping,
    pub x_axis: Vec3d,
    pub y_axis: Vec3d,
    pub z_axis: Vec3d,
}
impl HorizontalTangentFrame {
    pub(crate) fn centre_at_elevation(self, elevation: f64) -> Vec3d {
        self.mapping.at_elevation(elevation)
    }
    fn at_elevation(self, elevation: f64) -> TangentFrame {
        TangentFrame {
            centre: self.centre_at_elevation(elevation),
            x_axis: self.x_axis,
            y_axis: self.y_axis,
            z_axis: self.z_axis,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct OrientedBrick {
    pub frame: TangentFrame,
    pub half_extent: Vec3d,
    pub curvature_error: f64,
}
pub struct WorldCoordinateSystem {
    radius: f64,
}
impl Default for WorldCoordinateSystem {
    fn default() -> Self {
        Self::new(EARTH_MEAN_RADIUS)
    }
}
impl WorldCoordinateSystem {
    pub fn new(radius: f64) -> Self {
        assert!(radius.is_finite() && radius > 0.0);
        Self { radius }
    }
    pub fn planet_radius(&self) -> f64 {
        self.radius
    }
    pub fn voxel_edge_length(&self) -> f64 {
        VOXEL_EDGE_LENGTH
    }
    pub fn map(&self, a: HorizontalAnchor, p: Vec3d) -> Vec3d {
        let (x, z) = (p.x - a.x, p.z - a.z);
        let distance = x.hypot(z);
        HorizontalMapping::new(self.radius, x, z, distance).at_elevation(p.y)
    }
    pub fn tangent_frame(&self, a: HorizontalAnchor, p: Vec3d) -> TangentFrame {
        self.horizontal_tangent_frame(a, p.x, p.z).at_elevation(p.y)
    }
    pub(crate) fn horizontal_tangent_frame(
        &self,
        a: HorizontalAnchor,
        x: f64,
        z: f64,
    ) -> HorizontalTangentFrame {
        let (x, z) = (x - a.x, z - a.z);
        let d = x.hypot(z);
        let mapping = HorizontalMapping::new(self.radius, x, z, d);
        if d == 0.0 {
            return HorizontalTangentFrame {
                mapping,
                x_axis: Vec3d::new(1.0, 0.0, 0.0),
                y_axis: Vec3d::new(0.0, 1.0, 0.0),
                z_axis: Vec3d::new(0.0, 0.0, 1.0),
            };
        }
        let (x, z) = (mapping.x, mapping.z);
        let (s, c) = (mapping.sine, mapping.cosine);
        let radial = Vec3d::new(x * c, -s, z * c);
        let circum = Vec3d::new(-z, 0.0, x);
        HorizontalTangentFrame {
            mapping,
            x_axis: radial * x - circum * z,
            y_axis: Vec3d::new(x * s, c, z * s),
            z_axis: radial * z + circum * x,
        }
    }
    pub fn orient_brick(&self, a: HorizontalAnchor, b: LogicalBounds) -> OrientedBrick {
        let half = (b.maximum - b.minimum) * 0.5;
        let h = half.x.hypot(half.z);
        let half_angle = (h / (2.0 * self.radius)).min(std::f64::consts::FRAC_PI_2);
        let tilt_angle = (h / self.radius).min(std::f64::consts::FRAC_PI_2);
        let sagitta_ratio = 2.0 * half_angle.sin().powi(2);
        OrientedBrick {
            frame: self.tangent_frame(a, (b.minimum + b.maximum) * 0.5),
            half_extent: half,
            curvature_error: self.radius * sagitta_ratio
                + half.y.abs() * tilt_angle.sin().max(sagitta_ratio),
        }
    }
    pub fn conservative_bounds(&self, a: HorizontalAnchor, b: LogicalBounds) -> CurvedBounds {
        let r =
            ((b.maximum - b.minimum) * 0.5).length() * (1.0 + b.maximum.y.max(0.0) / self.radius);
        let c = self.map(a, (b.minimum + b.maximum) * 0.5);
        let e = Vec3d::new(r, r, r);
        CurvedBounds {
            minimum: c - e,
            maximum: c + e,
        }
    }
    pub fn horizon_angle(&self, h: f64) -> f64 {
        self.visible_surface_radius(0.0, h, 0.0) / self.radius
    }
    pub fn visible_surface_radius(&self, observer: f64, surface: f64, solid_floor: f64) -> f64 {
        if solid_floor <= -self.radius || observer < solid_floor {
            return std::f64::consts::PI * self.radius;
        }
        let angle = |height: f64| {
            let altitude = (height - solid_floor).max(0.0);
            // Tangent length avoids acos cancellation close to the ground.
            (altitude * (2.0 * (self.radius + solid_floor) + altitude))
                .sqrt()
                .atan2(self.radius + solid_floor)
        };
        self.radius * (angle(observer) + angle(surface))
    }
    pub fn might_be_visible(
        &self,
        a: HorizontalAnchor,
        h: f64,
        b: LogicalBounds,
        surface_elevations: [f64; 2],
    ) -> bool {
        let [floor, ceiling] = surface_elevations;
        if floor <= -self.radius || h < floor {
            return true;
        }
        let dx = a.x - a.x.clamp(b.minimum.x, b.maximum.x);
        let dz = a.z - a.z.clamp(b.minimum.z, b.maximum.z);
        let visible = self.visible_surface_radius(h, b.maximum.y.min(ceiling), floor);
        let rounding = 8.0 * f64::EPSILON * a.x.abs().max(a.z.abs()).max(visible);
        dx.hypot(dz) <= visible + VOXEL_EDGE_LENGTH + rounding
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original_frame(radius: f64, anchor: HorizontalAnchor, p: Vec3d) -> TangentFrame {
        let (dx, dz) = (p.x - anchor.x, p.z - anchor.z);
        let distance = dx.hypot(dz);
        if distance == 0.0 {
            return TangentFrame {
                centre: Vec3d::new(0.0, p.y, 0.0),
                x_axis: Vec3d::new(1.0, 0.0, 0.0),
                y_axis: Vec3d::new(0.0, 1.0, 0.0),
                z_axis: Vec3d::new(0.0, 0.0, 1.0),
            };
        }
        let theta = distance / radius;
        let horizontal = (radius + p.y) * theta.sin();
        let centre = Vec3d::new(
            dx / distance * horizontal,
            -2.0 * radius * (theta * 0.5).sin().powi(2) + p.y * theta.cos(),
            dz / distance * horizontal,
        );
        let (x, z) = (dx / distance, dz / distance);
        let (s, c) = theta.sin_cos();
        let radial = Vec3d::new(x * c, -s, z * c);
        let circum = Vec3d::new(-z, 0.0, x);
        TangentFrame {
            centre,
            x_axis: radial * x - circum * z,
            y_axis: Vec3d::new(x * s, c, z * s),
            z_axis: radial * z + circum * x,
        }
    }

    #[test]
    fn shared_horizontal_mapping_preserves_original_float_bits() {
        let bits = |v: Vec3d| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
        for radius in [0.125, 1.0, 97.25, EARTH_MEAN_RADIUS, 1e15] {
            let coordinates = WorldCoordinateSystem::new(radius);
            for anchor in [
                HorizontalAnchor::default(),
                HorizontalAnchor { x: -0.0, z: 0.0 },
                HorizontalAnchor {
                    x: 123.456,
                    z: -78.901,
                },
                HorizontalAnchor { x: -1e12, z: 1e12 },
            ] {
                for [x, z] in [
                    [anchor.x, anchor.z],
                    [anchor.x + 0.0625, anchor.z],
                    [anchor.x, anchor.z - 0.0625],
                    [-1e12, 1e12],
                    [1e12, -1e12],
                    [
                        i64::MIN as f64 * VOXEL_EDGE_LENGTH,
                        i64::MAX as f64 * VOXEL_EDGE_LENGTH,
                    ],
                    [
                        i64::MAX as f64 * VOXEL_EDGE_LENGTH,
                        i64::MIN as f64 * VOXEL_EDGE_LENGTH,
                    ],
                    [-0.000001, 0.0000001],
                ] {
                    let shared = coordinates.horizontal_tangent_frame(anchor, x, z);
                    for elevation in [-1e12, -radius, -0.0, 0.0, 123.456, 1e12] {
                        let p = Vec3d::new(x, elevation, z);
                        let expected = original_frame(radius, anchor, p);
                        let actual = shared.at_elevation(elevation);
                        assert_eq!(bits(actual.centre), bits(expected.centre));
                        assert_eq!(bits(actual.x_axis), bits(expected.x_axis));
                        assert_eq!(bits(actual.y_axis), bits(expected.y_axis));
                        assert_eq!(bits(actual.z_axis), bits(expected.z_axis));
                        assert_eq!(bits(coordinates.map(anchor, p)), bits(expected.centre));
                    }
                }
            }
        }
    }
}
