//! What has to be loaded around a camera.

use crate::{
    camera::Camera,
    sector::SECTOR_EDGE,
    streaming::SPANS,
    terrain::{MAXIMUM_HEIGHT, MINIMUM_HEIGHT},
    world::{PLANET_RADIUS, VOXEL_EDGE},
};

/// Largest edge of a voxel on the screen, in pixels at the image's centre, where a level
/// takes over from the next finer one. Such voxels are shaded as the full-size voxels
/// they stand for, so this only has to hide their outlines.
const LARGEST_COARSE_VOXEL: f64 = 0.45;

#[derive(Clone, Copy, Debug)]
pub struct View {
    /// In base voxels.
    pub camera: [f64; 3],
    /// How far terrain can be visible, in base voxels.
    pub reach: f64,
    /// Sectors along each edge of the boxes that keep voxels small on the screen.
    pub span: i64,
}
impl View {
    /// What a camera sees in an image of that many rows of pixels.
    pub fn new(camera: &Camera, image_height: u32) -> Self {
        let half_height = f64::from(camera.fov.to_radians() * 0.5).tan();
        // Pixels covered by something as large as it is far away.
        let focal = f64::from(image_height) * 0.5 / half_height;
        // Level n + 1 begins half a box, or span / 2 * SECTOR_EDGE voxels of level n, away
        // from the camera, and its voxels are twice as large as those.
        let span = 4.0 * focal / (LARGEST_COARSE_VOXEL * SECTOR_EDGE as f64);
        Self {
            camera: camera.position.map(|axis| axis / VOXEL_EDGE),
            reach: reach(camera.position[1]) / VOXEL_EDGE,
            span: ((span / 2.0).ceil() as i64 * 2).clamp(*SPANS.start(), *SPANS.end()),
        }
    }
}

/// How far terrain can be visible from a height above sea level, in metres: the
/// line of sight that grazes the lowest ground and still meets the highest.
fn reach(height: f64) -> f64 {
    let floor = PLANET_RADIUS + f64::from(MINIMUM_HEIGHT) * VOXEL_EDGE;
    let to_horizon = |height: f64| (floor / (PLANET_RADIUS + height).max(floor)).acos();
    PLANET_RADIUS * (to_horizon(height) + to_horizon(f64::from(MAXIMUM_HEIGHT) * VOXEL_EDGE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_grows_with_height_and_stays_finite_underground() {
        let sea_level = reach(0.0);
        assert!((150_000.0..160_000.0).contains(&sea_level), "{sea_level}");
        assert!(reach(500.0) > sea_level);
        assert!(reach(-10_000.0) > 90_000.0);
        // Every level together reaches the horizon from any mountain.
        let covered = *SPANS.start() as f64 / 2.0 * SECTOR_EDGE as f64 * VOXEL_EDGE * 2048.0;
        assert!(covered > reach(2_000.0));
    }

    #[test]
    fn boxes_are_as_wide_as_the_pixels_call_for() {
        let mut camera = Camera::new(10.0, 0.0);
        let span = |camera: &Camera, lines| View::new(camera, lines).span;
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
        let position = View::new(&camera, 1440).camera;
        assert_eq!(position, camera.position.map(|axis| axis * 16.0));
    }
}
