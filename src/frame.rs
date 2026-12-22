//! What the shaders need to know about one frame.
//!
//! The layouts match `shaders/world.glsl`. Everything is relative to the camera or
//! to a level's box, so 32-bit floats lose nothing far from the map's origin.

use crate::{
    camera::Camera,
    globe::{self, Chart, Globe},
    level::{Contents, Groups, LEVELS, LevelBox},
    openness::{FillJob, JOBS, SCALES, ScaleUniform},
    streaming::Streamer,
    terrain::{BASE_HEIGHT, MAXIMUM_HEIGHT},
    torus::slot,
    vector::{Complex, Vector, cross, divide, dot, length, multiply, square_length},
    view::Sight,
    world::{SECTOR_EDGE, SUN, VOXEL_EDGE},
};

/// Cells at the border of a level's box that rays never enter, so that lookups
/// around a voxel stay inside the box.
const BORDER: i32 = 4;
/// Terms of the power series that leads rays over the map. They are good for this share of the
/// way to the closest corner of the cube.
const PATH_TERMS: usize = 7;
const PATH_REACH: f64 = 0.25;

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

/// A [`globe::Corner`], and what lies behind another one.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CornerUniform {
    point: [f32; 2],
    closeness: [f32; 2],
    size2: f32,
    cube: [f32; 2],
    scale: [f32; 2],
    place: [f32; 2],
    gates: [[f32; 2]; 2],
    pivot: [f32; 2],
    turn: [f32; 2],
}
impl From<globe::Corner> for CornerUniform {
    fn from(corner: globe::Corner) -> Self {
        let uniform = Self {
            point: single(corner.point),
            closeness: single(divide([1.0, 0.0], corner.point)),
            size2: square_length(corner.point) as f32,
            cube: single(corner.cube),
            scale: single(corner.scale),
            place: single(corner.place),
            ..Self::default()
        };
        match corner.gate() {
            Some(gate) => Self {
                gates: gate.sides.map(single),
                pivot: single(gate.pivot),
                turn: single(gate.turn),
                ..uniform
            },
            None => uniform,
        }
    }
}
fn single(a: Complex) -> [f32; 2] {
    a.map(|part| part as f32)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameUniform {
    right: [f32; 3],
    radius: f32,
    up: [f32; 3],
    distance: f32,
    forward: [f32; 3],
    pixel: f32,
    sun: [f32; 3],
    image: [f32; 2],
    range: f32,
    top: f32,
    ball_radius: f32,
    ball_tangent: f32,
    first_level: u32,
    end_level: u32,
    corner_count: u32,
    table: u64,
    chart: [[f32; 2]; PATH_TERMS],
    corners: [CornerUniform; 8],
    cap: f32,
    cap_angle: f32,
    from_corner: [f32; 2],
    levels: [LevelUniform; LEVELS],
    scales: [ScaleUniform; SCALES],
}
/// Where the groups of all levels, and then the jobs, follow the uniform in a frame's
/// buffer.
pub const GROUPS_OFFSET: usize = size_of::<FrameUniform>();
pub const JOBS_OFFSET: usize = GROUPS_OFFSET + LEVELS * size_of::<Groups>();
pub const FRAME_BYTES: usize = JOBS_OFFSET + JOBS * size_of::<FillJob>();

impl FrameUniform {
    /// Describes the camera, which is where the streamer's last update has seen it, and the
    /// boxes that are visible now. O(LEVELS + PATH_TERMS^2).
    pub fn new(
        camera: &Camera,
        image: [u32; 2],
        streamer: &Streamer,
        table: u64,
        scales: [ScaleUniform; SCALES],
    ) -> Self {
        let half_height = (camera.fov.to_radians() * 0.5).tan();
        let half_width = half_height * image[0] as f32 / image[1] as f32;
        let distance = length(camera.position);
        let globe = streamer.globe();
        let chart = globe.chart(streamer.map().tile, camera.up());
        // The camera's directions along the axes of the map.
        let on_map = |way: Vector| chart.axes.map(|axis| dot(way, axis) as f32);
        let ahead = on_map(camera.heading);
        let [right, up] = [cross(camera.up(), camera.heading), camera.up()].map(on_map);
        let (pitch_sine, pitch_cosine) = camera.pitch.sin_cos();
        let mixed = |a: f32, b: f32| std::array::from_fn(|i| a * ahead[i] + b * up[i]);

        let sight = Sight::from(globe, distance);
        let corner_count = chart.corners_within(sight.angle, PATH_REACH);
        let corners = chart.corners(globe.locate(streamer.map().tile, camera.up()));
        let mut power = [1.0, 0.0];
        let chart_terms = chart.outward().map(|term| {
            power = multiply(power, corners[0].point);
            single(multiply(term, power))
        });

        let mut levels = [LevelUniform::default(); LEVELS];
        let (mut first_level, mut end_level) = (0, 0);
        let (mut summit, mut bedrock) = (f32::NEG_INFINITY, f32::INFINITY);
        // Close to a corner, shaders work out themselves how much it bends rays.
        let mut bend = planet_bend(globe, distance);
        if corner_count == 0 {
            bend = bend.hypot(grid_bend(&chart));
        }
        // Close to the ground, what has not loaded yet stays black: nothing there is smooth.
        let is_ball_visible =
            !streamer.is_covered() && streamer.camera()[1] > f64::from(MAXIMUM_HEIGHT);
        let ball = if is_ball_visible {
            globe.distance(f64::from(BASE_HEIGHT))
        } else {
            0.0
        };
        for (index, level) in levels.iter_mut().enumerate().rev() {
            if let Some(visible) = streamer.visible(index) {
                let uniform = level_uniform(
                    index,
                    visible,
                    streamer.contents(index),
                    streamer.camera(),
                    bend,
                );
                first_level = index;
                end_level = end_level.max(index + 1);
                summit = summit.max(uniform.summit);
                bedrock = bedrock.min(uniform.bedrock);
                *level = LevelUniform {
                    summit,
                    bedrock,
                    ..uniform
                };
            }
        }
        Self {
            right: right.map(|axis| axis * half_width),
            radius: (globe.radius / VOXEL_EDGE) as f32,
            up: mixed(-pitch_sine * half_height, pitch_cosine * half_height),
            distance: distance as f32,
            forward: mixed(pitch_cosine, pitch_sine),
            pixel: 2.0 * half_height / image[1] as f32,
            sun: on_map(SUN),
            image: image.map(|axis| axis as f32),
            range: sight.range as f32,
            top: globe.distance(streamer.camera()[1] + f64::from(summit)) as f32,
            ball_radius: ball as f32,
            ball_tangent: ((distance - ball) * (distance + ball)).sqrt() as f32,
            first_level: first_level as u32,
            end_level: end_level as u32,
            corner_count: corner_count as u32,
            table,
            chart: chart_terms,
            corners: corners.map(CornerUniform::from),
            cap: globe.cap() as f32,
            cap_angle: globe::cap_angle() as f32,
            from_corner: single(corners[0].uncapped_way()),
            levels,
            scales,
        }
    }
}

/// How much the ways of rays over the map bend at most because the ground falls away below them,
/// as the reciprocal of a radius in metres. The camera is some metres from the planet's centre.
fn planet_bend(globe: Globe, distance: f64) -> f64 {
    // Metres there are longer on the map, and so bend more, the closer they are to the centre.
    let lowest = distance.min(globe.radius);
    globe.radius / (lowest * lowest)
}
/// The same for how much the grid itself bends: where voxels become narrower to one side, rays
/// turn away from there. That matters more the narrower they are.
fn grid_bend(chart: &Chart) -> f64 {
    VOXEL_EDGE / (4.0 * chart.reach() * chart.width * chart.width)
}

/// Describes a level's visible box around a camera position on the map, in full-size voxels.
/// Rays there `bend` as [`planet_bend`] says. O(1).
fn level_uniform(
    index: usize,
    visible: LevelBox,
    contents: &Contents,
    camera: [f64; 3],
    bend: f64,
) -> LevelUniform {
    let edge = SECTOR_EDGE as i64;
    let scale = f64::from(1u32 << index);
    let origin = visible.origin();
    let corner: [i32; 3] =
        std::array::from_fn(|axis| ((visible.minimum[axis] - origin[axis]) * edge) as i32);
    let camera = camera.map(|axis| axis / scale);
    let camera_cell: [i32; 3] =
        std::array::from_fn(|axis| (camera[axis].floor() as i64 - origin[axis] * edge) as i32);
    let far: [i32; 3] = {
        let size = visible.size();
        std::array::from_fn(|axis| corner[axis] + (size[axis] * edge) as i32)
    };
    let (mut minimum, mut maximum) = (
        corner.map(|axis| axis + BORDER),
        far.map(|axis| axis - BORDER),
    );
    // Boxes are higher than they are wide, but coarser voxels are good enough that far away.
    let reach = (visible.span * edge / 2) as i32;
    minimum[1] = minimum[1].max(camera_cell[1] - reach);
    maximum[1] = maximum[1].min(camera_cell[1] + reach);
    let highest = corner[1] + contents.occupied[1] as i32;
    let origin_slot = origin.map(|axis| slot(axis) as u32);
    let buried = corner[1] + contents.buried as i32;
    // In cells.
    let above_camera = |row: i32| f64::from(row - camera_cell[1]) - (camera[1] - camera[1].floor());
    LevelUniform {
        camera_cell,
        voxel: scale as f32,
        camera_fraction: camera.map(|axis| (axis - axis.floor()) as f32),
        // An arc of radius r rises above a chord of length c by c^2 / 8r: here an eighth voxel.
        chord: (VOXEL_EDGE * scale / bend).sqrt() as f32,
        minimum,
        // A quarter voxel covers what chords and rounding may add.
        summit: ((above_camera(highest) + 0.25) * scale) as f32,
        maximum,
        origin_slot: origin_slot[1] | origin_slot[0] << 8 | origin_slot[2] << 16,
        lowest: corner[1] + (contents.occupied[0] as i32).max(BORDER),
        highest: highest.min(far[1] - BORDER),
        buried,
        bedrock: if contents.buried > 0 {
            ((above_camera(buried) - 0.25) * scale) as f32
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
            FrameUniform: right, radius, up, distance, forward, pixel, sun, image, range,
            top, ball_radius, ball_tangent, first_level, end_level, corner_count, table, chart, corners, cap, cap_angle,
            from_corner, levels, scales
        );
        for (name, offset) in [("groups", GROUPS_OFFSET), ("jobs", JOBS_OFFSET)] {
            frame.push(Field {
                name: name.to_owned(),
                offset,
                element: "struct",
            });
        }
        assert_eq!(glsl::layout("Frame"), (frame, JOBS_OFFSET));
        let corner = fields!(
            CornerUniform: point, closeness, size2, cube, scale, place, gates, pivot, turn
        );
        assert_eq!(glsl::layout("Corner"), (corner, size_of::<CornerUniform>()));
        glsl::assert_constants(&[
            ("path_terms", PATH_TERMS as f64),
            ("path_reach", PATH_REACH),
        ]);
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
            voxel: 2.0,
            camera_fraction: [0.75, 0.5, 0.0],
            chord: 1000.0,
            minimum: [512 + 4, 768 + 4, 256 + 4],
            summit: (-10.5 + 0.25) * 2.0,
            // Rays get as far upwards as half the width.
            maximum: [512 + 5120 - 4, 768 + 1310 + 2560, 256 + 5120 - 4],
            origin_slot: 52 << 8 | 4 << 16,
            lowest: 768 + 100,
            highest: 768 + 1300,
            buried: 768 + 64,
            bedrock: (64.0 - 1300.0 - 10.5 - 0.25) * 2.0,
            loaded: 1,
        };
        // Voxels of an eighth of a metre on a planet with a radius of 8000 kilometres.
        let bend = 1.0 / 8.0e6;
        assert_eq!(level_uniform(1, visible, &contents, camera, bend), expected);

        // Rays stay off the box's border, and nothing below them is known to be solid.
        let height = visible.size()[1] as u32 * 256;
        (contents.occupied, contents.buried) = ([0, height], 0);
        let uniform = level_uniform(1, visible, &contents, camera, bend);
        let highest = 768 + height as i32 - 4;
        assert_eq!([uniform.lowest, uniform.highest], [768 + 4, highest]);
        assert_eq!(uniform.bedrock, f32::NEG_INFINITY);
    }
}
