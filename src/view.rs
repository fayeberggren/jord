//! What has to be loaded around a camera.

use crate::{
    camera::Camera,
    globe::{Face, Globe},
    level::SPANS,
    terrain::Terrain,
    vector::{Vector, length},
    world::{SECTOR_EDGE, VOXEL_EDGE},
};

/// Largest edge of a voxel on the screen, in pixels at the image's centre, where a level
/// takes over from the next finer one. Such voxels are shaded as the full-size voxels
/// they stand for, so this only has to hide their outlines.
const LARGEST_COARSE_VOXEL: f64 = 0.45;

#[derive(Clone, Copy, Debug)]
pub struct View {
    /// From the planet's centre to the camera in round space, with length one.
    pub direction: Vector,
    /// From there, in metres.
    pub distance: f64,
    /// How far terrain can be visible along x or z of the map, in full-size voxels.
    pub reach: f64,
    /// Sectors along x and z of the boxes that keep voxels small on the screen.
    pub span: i64,
}
/// How much wider than the way to the ground a box has to be before it is loaded, so that this
/// is over when the box is needed.
const HEADSTART: f64 = 1.25;
/// From how far above its highest ground a body needs no level, however many pixels an image has,
/// in metres.
pub fn loading_height(terrain: Terrain) -> f64 {
    HEADSTART * box_reach(*SPANS.end()) * f64::from(1u32 << terrain.levels())
}
/// How far a box of full-size voxels, `span` sectors wide, reaches from its middle, in metres.
fn box_reach(span: i64) -> f64 {
    0.5 * span as f64 * SECTOR_EDGE as f64 * VOXEL_EDGE
}
impl View {
    /// What a camera sees of a planet in an image of that many rows of pixels. The planet has
    /// something between the heights of its `range`, in voxels.
    pub fn new(camera: &Camera, globe: Globe, range: [f64; 2], image_height: u32) -> Self {
        let half_height = f64::from(camera.half_height());
        // Pixels covered by something as large as it is far away.
        let focal = f64::from(image_height) * 0.5 / half_height;
        // Level n + 1 begins half a box, or span / 2 * SECTOR_EDGE voxels of level n, away
        // from the camera, and its voxels are twice as large as those.
        let span = 4.0 * focal / (LARGEST_COARSE_VOXEL * SECTOR_EDGE as f64);
        let place = camera.round_place();
        let distance = length(place);
        let direction = place.map(|axis| axis / distance);
        let chart = globe.chart(Face::of(direction).tile(), direction);
        let span = ((span / 2.0).ceil() as i64 * 2).clamp(*SPANS.start(), *SPANS.end());
        Self {
            direction,
            distance,
            reach: chart.furthest(Sight::from(globe, range, distance).angle),
            span,
        }
    }
    /// The finest level that is needed: no box of a finer one would hold anything, as that is
    /// at most `summit` metres from the planet's centre. From far away, no level is needed.
    pub fn finest(&self, summit: f64) -> u32 {
        let boxes = (self.distance - summit) / (HEADSTART * box_reach(self.span));
        boxes.max(1.0).log2().ceil() as u32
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
    /// From some metres from the planet's centre. The `range` is that of [`View::new`].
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
    use crate::{shape::Shape, terrain::DEFAULT_SEED, vector::unit, world::EARTH_RADIUS};

    const UP: Vector = [0.0, 1.0, 0.0];

    fn terrain() -> Terrain {
        Terrain::new(DEFAULT_SEED, EARTH_RADIUS)
    }

    fn view(camera: &Camera, lines: u32) -> View {
        View::new(camera, terrain().globe(), terrain().range(), lines)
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
    fn no_level_is_loaded_that_ends_above_the_ground() {
        let summit = terrain().globe().distance(terrain().range()[1]);
        let finest = |height: f64| {
            let camera = Camera::new(Shape::ROUND, UP, EARTH_RADIUS + height, 0.0);
            view(&camera, 1440).finest(summit)
        };
        // From some metres above sea level on.
        let documented = [
            (0.0, 0),
            (800.0, 0),
            (1000.0, 1),
            (10_000.0, 6),
            (100_000.0, 9),
            (1e6, 12),
            (2e6, 13),
            (3e6, 14),
            (1e7, 16),
        ];
        for (height, expected) in documented {
            assert_eq!(finest(height), expected, "{height} metres");
        }
    }

    #[test]
    fn boxes_are_as_wide_as_the_pixels_call_for() {
        let mut camera = Camera::new(
            Shape::ROUND,
            unit([0.2, 0.3, 1.0]),
            EARTH_RADIUS + 10.0,
            0.0,
        );
        let span = |camera: &Camera, lines| view(camera, lines).span;
        let documented = [
            (100, 20),
            (1055, 20),
            (1080, 22),
            (1440, 28),
            (2160, 42),
            (3062, 60),
            (9000, 60),
        ];
        for (lines, expected) in documented {
            assert_eq!(span(&camera, lines), expected, "{lines} lines");
        }
        camera.fov = 90.0;
        assert_eq!(span(&camera, 1440), 26);
    }
}
