//! What the shaders need to know about one frame.
//!
//! The layouts match `shaders/world.glsl`. Everything is relative to the camera or
//! to a level's box, so 32-bit floats stay exact at any distance from the origin.

use crate::{
    camera::Camera,
    openness::{JOBS, Job, SCALES, ScaleUniform},
    sector::SECTOR_EDGE,
    streaming::{Groups, LEVELS, SPANS, Streamer, View},
    terrain::{MAXIMUM_HEIGHT, MINIMUM_HEIGHT},
    torus::slot,
};

/// Edge of a full-size voxel in metres.
pub const VOXEL_EDGE: f64 = 1.0 / 16.0;
/// Earth's mean radius in metres.
pub const PLANET_RADIUS: f64 = 6_371_000.0;
/// Cells at the border of a level's box that rays never enter, so that lookups
/// around a voxel stay inside the box.
const BORDER: i32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LevelUniform {
    camera_cell: [i32; 3],
    voxel: f32,
    camera_fraction: [f32; 3],
    chord: f32,
    minimum: [i32; 3],
    summit: f32,
    maximum: [i32; 3],
    origin_slot: u32,
    lowest: i32,
    highest: i32,
    buried: i32,
    bedrock: f32,
    loaded: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameUniform {
    right: [f32; 3],
    planet_radius: f32,
    up: [f32; 3],
    camera_height: f32,
    forward: [f32; 3],
    pixel: f32,
    image: [f32; 2],
    range: f32,
    /// Keeps the addresses and masks behind it on multiples of eight.
    unused: u32,
    table: u64,
    levels: [LevelUniform; LEVELS],
    scales: [ScaleUniform; SCALES],
}
/// Where the groups of all levels, and then the jobs, follow the uniform in a frame's
/// buffer.
pub const GROUPS_OFFSET: usize = size_of::<FrameUniform>();
pub const JOBS_OFFSET: usize = GROUPS_OFFSET + LEVELS * size_of::<Groups>();
pub const FRAME_BYTES: usize = JOBS_OFFSET + JOBS * size_of::<Job>();

impl FrameUniform {
    /// Describes the camera and the boxes that are visible now. O(LEVELS).
    pub fn new(
        camera: &Camera,
        image: [u32; 2],
        streamer: &Streamer,
        table: u64,
        scales: [ScaleUniform; SCALES],
    ) -> Self {
        let half_height = (camera.fov.to_radians() * 0.5).tan();
        let half_width = half_height * image[0] as f32 / image[1] as f32;
        let (yaw_sine, yaw_cosine) = camera.yaw.sin_cos();
        let (pitch_sine, pitch_cosine) = camera.pitch.sin_cos();
        let position = camera.position.map(|axis| axis / VOXEL_EDGE);

        let mut levels = [LevelUniform::default(); LEVELS];
        let (mut summit, mut bedrock) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut range = 0.0f32;
        for (index, level) in levels.iter_mut().enumerate().rev() {
            if let Some(uniform) = level_uniform(streamer, index, position) {
                summit = summit.max(uniform.summit);
                bedrock = bedrock.min(uniform.bedrock);
                range = range.max((uniform.maximum[0] - uniform.minimum[0]) as f32 * uniform.voxel);
                *level = LevelUniform {
                    summit,
                    bedrock,
                    ..uniform
                };
            }
        }
        Self {
            right: [yaw_cosine * half_width, 0.0, -yaw_sine * half_width],
            planet_radius: PLANET_RADIUS as f32,
            up: [
                -yaw_sine * pitch_sine * half_height,
                pitch_cosine * half_height,
                -yaw_cosine * pitch_sine * half_height,
            ],
            camera_height: camera.position[1] as f32,
            forward: [
                yaw_sine * pitch_cosine,
                pitch_sine,
                yaw_cosine * pitch_cosine,
            ],
            pixel: 2.0 * half_height / image[1] as f32,
            image: image.map(|axis| axis as f32),
            range,
            unused: 0,
            table,
            levels,
            scales,
        }
    }
}

fn level_uniform(streamer: &Streamer, index: usize, camera: [f64; 3]) -> Option<LevelUniform> {
    let visible = streamer.visible(index)?;
    let contents = streamer.contents(index);
    let edge = SECTOR_EDGE as i64;
    let scale = f64::from(1u32 << index);
    let voxel = VOXEL_EDGE * scale;
    let origin = visible.origin();
    let corner: [i32; 3] =
        std::array::from_fn(|axis| ((visible.minimum[axis] - origin[axis]) * edge) as i32);
    let camera = camera.map(|axis| axis / scale);
    let camera_cell: [i32; 3] =
        std::array::from_fn(|axis| (camera[axis].floor() as i64 - origin[axis] * edge) as i32);
    let far = (visible.span * edge) as i32;
    let highest = corner[1] + contents.occupied[1] as i32;
    let origin_slot = origin.map(|axis| slot(axis) as u32);
    let buried = corner[1] + contents.buried as i32;
    // In cells.
    let above_camera = |row: i32| f64::from(row - camera_cell[1]) - (camera[1] - camera[1].floor());
    Some(LevelUniform {
        camera_cell,
        voxel: voxel as f32,
        camera_fraction: camera.map(|axis| (axis - axis.floor()) as f32),
        // The arc rises above a chord of length c by c^2 / 8R: here an eighth voxel.
        chord: (PLANET_RADIUS * voxel).sqrt() as f32,
        minimum: corner.map(|axis| axis + BORDER),
        // A quarter voxel covers what chords and rounding may add.
        summit: ((above_camera(highest) + 0.25) * voxel) as f32,
        maximum: corner.map(|axis| axis + far - BORDER),
        origin_slot: origin_slot[1] | origin_slot[0] << 8 | origin_slot[2] << 16,
        lowest: corner[1] + (contents.occupied[0] as i32).max(BORDER),
        highest: highest.min(corner[1] + far - BORDER),
        buried,
        bedrock: if contents.buried > 0 {
            ((above_camera(buried) - 0.25) * voxel) as f32
        } else {
            f32::NEG_INFINITY
        },
        loaded: 1,
    })
}

/// Largest edge of a voxel on the screen, in pixels at the image's centre, where a level
/// takes over from the next finer one. Such voxels are shaded as the full-size voxels
/// they stand for, so this only has to hide their outlines.
const LARGEST_COARSE_VOXEL: f64 = 0.45;

/// What to load for a camera and an image height in pixels.
pub fn view(camera: &Camera, image_height: u32) -> View {
    let half_height = f64::from(camera.fov.to_radians() * 0.5).tan();
    // Pixels covered by something as large as it is far away.
    let focal = f64::from(image_height) * 0.5 / half_height;
    // Level n + 1 begins half a box, or span / 2 * SECTOR_EDGE voxels of level n, away
    // from the camera, and its voxels are twice as large as those.
    let span = 4.0 * focal / (LARGEST_COARSE_VOXEL * SECTOR_EDGE as f64);
    View {
        camera: camera.position.map(|axis| axis / VOXEL_EDGE),
        reach: reach(camera.position[1]) / VOXEL_EDGE,
        span: ((span / 2.0).ceil() as i64 * 2).clamp(*SPANS.start(), *SPANS.end()),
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
    use crate::{
        glsl::{self, fields},
        torus::SLOTS,
    };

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
    fn the_uniform_matches_the_shaders() {
        let level = fields!(
            LevelUniform: camera_cell, voxel, camera_fraction, chord, minimum, summit, maximum,
            origin_slot, lowest, highest, buried, bedrock, loaded
        );
        assert_eq!(glsl::layout("Level"), (level, size_of::<LevelUniform>()));
        let mut frame = fields!(
            FrameUniform: right, planet_radius, up, camera_height, forward, pixel, image, range,
            unused, table, levels, scales
        );
        frame.push(("groups".to_owned(), GROUPS_OFFSET));
        frame.push(("jobs".to_owned(), JOBS_OFFSET));
        assert_eq!(glsl::layout("Frame"), (frame, JOBS_OFFSET));
        assert_eq!(glsl::constant("level_count"), LEVELS as f64);
        assert_eq!(glsl::constant("scale_count"), SCALES as f64);
        assert_eq!(glsl::constant("slots"), SLOTS as f64);
        assert_eq!(glsl::constant("voxel_edge"), VOXEL_EDGE);
    }
}
