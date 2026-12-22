//! What has to be loaded around a camera.

use crate::{
    camera::Camera,
    globe::Face,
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
    /// From the planet's centre to the camera, with length one.
    pub direction: Vector,
    /// Above sea level, in full-size voxels.
    pub height: f64,
    /// How far terrain can be visible along x or z of the map, in full-size voxels.
    pub reach: f64,
    /// Sectors along each edge of the boxes that keep voxels small on the screen.
    pub span: i64,
    /// The finest level that is needed: no box of a finer one would hold any ground. From far
    /// away that is true for all of them.
    pub finest: u32,
}
/// How much wider than the way to the ground a box has to be before it is loaded, so that this
/// is over when the box is needed.
const HEADSTART: f64 = 1.25;
impl View {
    /// What a camera sees of a planet in an image of that many rows of pixels.
    pub fn new(camera: &Camera, terrain: Terrain, image_height: u32) -> Self {
        let globe = terrain.globe();
        let half_height = f64::from(camera.fov.to_radians() * 0.5).tan();
        // Pixels covered by something as large as it is far away.
        let focal = f64::from(image_height) * 0.5 / half_height;
        // Level n + 1 begins half a box, or span / 2 * SECTOR_EDGE voxels of level n, away
        // from the camera, and its voxels are twice as large as those.
        let span = 4.0 * focal / (LARGEST_COARSE_VOXEL * SECTOR_EDGE as f64);
        let distance = length(camera.position);
        let direction = camera.position.map(|axis| axis / distance);
        let chart = globe.chart(Face::of(direction).tile(), direction);
        let span = ((span / 2.0).ceil() as i64 * 2).clamp(*SPANS.start(), *SPANS.end());
        let [_, summit] = terrain.range();
        let above_ground = distance - globe.distance(summit);
        let reach = 0.5 * span as f64 * SECTOR_EDGE as f64 * VOXEL_EDGE;
        let finest = (above_ground / (HEADSTART * reach)).max(1.0).log2().ceil();
        Self {
            direction,
            height: globe.height(distance),
            reach: chart.furthest(Sight::from(terrain, distance).angle),
            span,
            finest: (finest as u32).min(terrain.levels()),
        }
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
    /// From some metres from the planet's centre.
    pub fn from(terrain: Terrain, distance: f64) -> Self {
        let [floor, summit] = (terrain.range()).map(|height| terrain.globe().distance(height));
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
    use crate::{terrain::DEFAULT_SEED, vector::unit, world::EARTH_RADIUS};

    const UP: Vector = [0.0, 1.0, 0.0];

    fn terrain() -> Terrain {
        Terrain::new(DEFAULT_SEED, EARTH_RADIUS)
    }

    #[test]
    fn terrain_is_in_sight_up_to_the_horizon() {
        let metres = |height: f64| {
            let sight = Sight::from(terrain(), EARTH_RADIUS + height);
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
        let finest = |height: f64| {
            let camera = Camera::new(UP, EARTH_RADIUS + height, 0.0);
            View::new(&camera, terrain(), 1440).finest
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
            (1e12, 14),
        ];
        for (height, expected) in documented {
            assert_eq!(finest(height), expected, "{height} metres");
        }
    }

    #[test]
    fn boxes_are_as_wide_as_the_pixels_call_for() {
        let mut camera = Camera::new(unit([0.2, 0.3, 1.0]), EARTH_RADIUS + 10.0, 0.0);
        let span = |camera: &Camera, lines| View::new(camera, terrain(), lines).span;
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
        let height = View::new(&camera, terrain(), 1440).height;
        assert!((height - 160.0).abs() < 0.01, "{height}");
    }
}
