//! What a camera sees of a planet, as far as loading depends on it.

use crate::{
    camera::Camera,
    cut::GREATEST_REACH,
    globe::Globe,
    terrain::Terrain,
    vector::{Vector, dot},
    world::VOXEL_EDGE,
};

/// Radians that the view may turn before what comes into it begins to matter.
const MARGIN: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The camera, in metres from the planet's centre.
    pub place: Vector,
    /// Where it looks, with length one.
    ahead: Vector,
    /// Half as high as the image is one metre away, and how many pixels that has.
    half_height: f64,
    lines: f64,
    /// How deep the image's corners lie, for each metre to what they show.
    least_depth: f64,
    /// The cosine and the sine of the angle between the image's middle and where the view ends, with
    /// room for turns.
    cone: [f64; 2],
    /// Of the camera, in full-size voxels per second.
    pub speed: f64,
}
/// How much wider than the way to the ground something has to be before it is loaded, so that this
/// is over when it is needed.
const HEADSTART: f64 = 1.25;
/// From how far above its highest ground a body needs no level, however many pixels an image has,
/// in metres.
pub fn loading_height(terrain: Terrain) -> f64 {
    HEADSTART * GREATEST_REACH * VOXEL_EDGE * f64::from(1u32 << terrain.levels())
}
impl View {
    /// What a camera that stands still sees in an image of so many pixels across and down.
    pub fn new(camera: &Camera, [width, height]: [u32; 2]) -> Self {
        let half_height = f64::from(camera.half_height());
        let aspect = f64::from(width) / f64::from(height);
        let corner = (half_height.hypot(half_height * aspect)).atan();
        let (sine, cosine) = (corner + MARGIN).sin_cos();
        Self {
            place: camera.position,
            ahead: camera.ahead,
            half_height,
            lines: f64::from(height),
            least_depth: corner.cos(),
            cone: [cosine, sine],
            speed: 0.0,
        }
    }
    /// The edge of a pixel in the middle of the image, one metre away.
    pub fn pixel(&self) -> f64 {
        2.0 * self.half_height / self.lines
    }
    /// The same for what may come into view: without any zoom.
    pub fn pixel_around(&self) -> f64 {
        2.0 * self.half_height.max(f64::from(Camera::usual_half_height())) / self.lines
    }
    /// How deep the closest part of a ball lies in the image, or `None` if all of it is out of view.
    /// The `way` leads there from the camera. O(1).
    pub fn depth(&self, way: Vector, radius: f64) -> Option<f64> {
        let along = dot(way, self.ahead);
        let across = (dot(way, way) - along * along).max(0.0).sqrt();
        let [cosine, sine] = self.cone;
        (across * cosine - along * sine <= radius).then_some(along - radius)
    }
    /// How deep what the image shows lies at least, for each metre to it.
    pub fn least_depth(&self) -> f64 {
        self.least_depth
    }
}

/// The furthest that terrain can be visible: along the line of sight that grazes the lowest
/// ground, or starts below it, and still meets the highest.
#[derive(Clone, Copy, Debug)]
pub struct Sight {
    /// As seen from the planet's centre.
    pub angle: f64,
    /// In metres.
    pub range: f64,
}
impl Sight {
    /// From some metres from the planet's centre, which has something between the heights of its
    /// `range`, in voxels.
    pub fn from(globe: Globe, range: [f64; 2], distance: f64) -> Self {
        let [floor, summit] = range.map(|height| globe.distance(height));
        let lowest = floor.min(distance);
        let ends = [distance, summit];
        Self {
            angle: ends.map(|end| (lowest / end).acos()).iter().sum(),
            range: (ends
                .map(|end| ((end - lowest) * (end + lowest)).sqrt())
                .iter())
            .sum(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{terrain::DEFAULT_SEED, world::EARTH_RADIUS};

    const UP: Vector = [0.0, 1.0, 0.0];

    fn terrain() -> Terrain {
        Terrain::new(DEFAULT_SEED, EARTH_RADIUS)
    }

    #[test]
    fn terrain_is_in_sight_up_to_the_horizon() {
        let metres = |height: f64| {
            let sight = Sight::from(terrain().globe(), terrain().range(), EARTH_RADIUS + height);
            let metres = sight.angle * EARTH_RADIUS;
            assert!((metres / sight.range - 1.0).abs() < 0.01);
            metres
        };
        let sea_level = metres(0.0);
        assert!((160_000.0..175_000.0).contains(&sea_level), "{sea_level}");
        assert!(metres(500.0) > sea_level);
        assert!(metres(-10_000.0) > 90_000.0);
    }

    #[test]
    fn what_is_in_view_has_a_depth() {
        let camera = Camera::new(UP, EARTH_RADIUS, 0.0);
        let view = View::new(&camera, [2560, 1440]);
        let ahead = camera.ahead.map(|axis| axis * 100.0);
        assert!((view.depth(ahead, 1.0).unwrap() - 99.0).abs() < 1e-6);
        assert_eq!(view.depth(ahead.map(|axis| -axis), 1.0), None);
        // Something beside the camera is not in view, unless it is large.
        let beside = UP.map(|axis| axis * 100.0);
        assert_eq!(view.depth(beside, 1.0), None);
        assert!(view.depth(beside, 99.0).is_some());
        assert!((view.pixel() / 0.001_272_7 - 1.0).abs() < 1e-3);
        assert_eq!(view.pixel(), view.pixel_around());
        // Zooming in makes pixels smaller only in view.
        let zoomed = View::new(
            &Camera {
                fov: 10.0,
                ..camera
            },
            [2560, 1440],
        );
        assert!(zoomed.pixel() < 0.1 * zoomed.pixel_around());
        assert_eq!(zoomed.pixel_around(), view.pixel());
    }
}
