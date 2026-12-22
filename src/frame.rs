//! What the shaders need to know about one frame.
//!
//! The layouts match `shaders/world.glsl`. Everything is relative to the camera or
//! to a level's box, so 32-bit floats lose nothing far from the origin.

use crate::{
    camera::Camera,
    level::{Contents, Groups, LEVELS, LevelBox},
    openness::{FillJob, JOBS, SCALES, ScaleUniform},
    sector::SECTOR_EDGE,
    streaming::Streamer,
    torus::slot,
    world::{PLANET_RADIUS, VOXEL_EDGE},
};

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
pub const FRAME_BYTES: usize = JOBS_OFFSET + JOBS * size_of::<FillJob>();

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
            if let Some(visible) = streamer.visible(index) {
                let uniform = level_uniform(index, visible, streamer.contents(index), position);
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

/// Describes a level's visible box around a camera position in base voxels. O(1).
fn level_uniform(
    index: usize,
    visible: LevelBox,
    contents: &Contents,
    camera: [f64; 3],
) -> LevelUniform {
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
    LevelUniform {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, Field, fields};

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
        for (name, offset) in [("groups", GROUPS_OFFSET), ("jobs", JOBS_OFFSET)] {
            frame.push(Field {
                name: name.to_owned(),
                offset,
                element: "struct",
            });
        }
        assert_eq!(glsl::layout("Frame"), (frame, JOBS_OFFSET));
        glsl::assert_constants(&[("voxel_edge", VOXEL_EDGE)]);
    }

    #[test]
    fn a_level_is_described_from_its_origin_and_the_camera() {
        let visible = LevelBox {
            minimum: [-10, 3, 5],
            span: 20,
        };
        assert_eq!(visible.origin(), [-12, 0, 4]);
        let mut contents = Contents::default();
        (contents.occupied, contents.buried) = ([100, 1300], 64);
        // Ten and a half cells of level 1 above everything solid.
        let cells = [-3.25, (3 * 256 + 1300) as f64 + 10.5, (5 * 256 + 7) as f64];
        let camera = cells.map(|axis| axis * 2.0);
        let expected = LevelUniform {
            camera_cell: [12 * 256 - 4, 768 + 1310, 256 + 7],
            voxel: 0.125,
            camera_fraction: [0.75, 0.5, 0.0],
            chord: (PLANET_RADIUS * 0.125).sqrt() as f32,
            minimum: [512 + 4, 768 + 4, 256 + 4],
            summit: (-10.5 + 0.25) * 0.125,
            maximum: [512, 768, 256].map(|corner| corner + 20 * 256 - 4),
            origin_slot: 52 << 8 | 4 << 16,
            lowest: 768 + 100,
            highest: 768 + 1300,
            buried: 768 + 64,
            bedrock: (64.0 - 1300.0 - 10.5 - 0.25) * 0.125,
            loaded: 1,
        };
        assert_eq!(level_uniform(1, visible, &contents, camera), expected);

        // Rays stay off the box's border, and nothing below them is known to be solid.
        (contents.occupied, contents.buried) = ([0, 20 * 256], 0);
        let uniform = level_uniform(1, visible, &contents, camera);
        assert_eq!([uniform.lowest, uniform.highest], [768 + 4, 768 + 5120 - 4]);
        assert_eq!(uniform.bedrock, f32::NEG_INFINITY);
    }
}
