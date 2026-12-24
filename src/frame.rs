//! What the shaders need to know about one frame.
//!
//! The layouts match `shaders/world.glsl`. Everything is relative to the camera or exact, so 32-bit
//! floats lose nothing far from the planet's centre.

use crate::{
    camera::Camera,
    cut::LEVELS,
    gas::{ROOTS, Root},
    glow::{GalaxyUniform, Glow, MOST_GALAXIES},
    ground::{self, EyeUniform, FACE_EYES},
    openness::{FillJob, JOBS, SCALES, ScaleUniform},
    pose::PLACE_SCALE,
    sky::{self, BallUniform, Ground},
    starlight::{DotListUniform, LISTS},
    streaming::Streamer,
    universe::{MOST_BODIES, Sky},
    vector::{Vector, length, unit},
    wisps::SIZES,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameUniform {
    right: [f32; 3],
    distance: f32,
    up: [f32; 3],
    pixel: f32,
    forward: [f32; 3],
    roughness: f32,
    sun: [f32; 3],
    broadest_waves: f32,
    camera: [f32; 3],
    column_count: u32,
    place: [i64; 3],
    columns: u64,
    known: u64,
    placed: u64,
    ground_blocks: u64,
    tiles_ground: u64,
    own_column: u64,
    own_cell: [i32; 3],
    edge: i32,
    image: [f32; 2],
    sides: [u32; 24],
    eyes: [EyeUniform; 6 * FACE_EYES],
    waves: [f32; LEVELS],
    known_places: u32,
    ball_count: u32,
    balls: [BallUniform; MOST_BODIES],
    dots: [DotListUniform; LISTS],
    star_axes: [[f32; 3]; 3],
    wisps: [[f32; 3]; SIZES],
    galaxy_count: u32,
    host: u32,
    smallest_galaxy: f32,
    galaxies: [GalaxyUniform; MOST_GALAXIES],
    gas_roots: [Root; ROOTS],
    gas_bricks: u64,
    tiles_gas: u64,
    pieces: u64,
    scales: [ScaleUniform; SCALES],
}
/// Where the jobs follow the uniform in a frame's buffer.
pub const JOBS_OFFSET: usize = size_of::<FrameUniform>();
pub const FRAME_BYTES: usize = JOBS_OFFSET + JOBS * size_of::<FillJob>();

/// The ground that a frame shows.
pub struct Shown {
    /// Entries for columns that may be in view, and places in the table of all that are loaded.
    pub columns: u32,
    pub known: u32,
    /// The addresses of these lists, of the pieces as the camera sees them, and of the lists of these for areas and
    /// tiles of the image.
    pub addresses: [u64; 5],
}
/// Everything further away than the bodies around the camera.
pub struct Beyond {
    pub dots: [DotListUniform; LISTS],
    pub glow: Glow,
    /// The addresses of all bricks of gas, of what there is for each tile of the image, and of lists of bricks
    /// for these.
    pub gas: [u64; 3],
}

impl FrameUniform {
    /// Describes the camera, which is where the streamer's last update has seen it.
    /// O(levels + balls * log balls + galaxies).
    pub fn new(
        camera: &Camera,
        sky: &Sky,
        image: [u32; 2],
        streamer: &Streamer,
        shown: Shown,
        scales: [ScaleUniform; SCALES],
        Beyond { dots, glow, gas }: Beyond,
    ) -> Self {
        let half_height = camera.half_height();
        let half_width = half_height * image[0] as f32 / image[1] as f32;
        let distance = length(camera.position);
        let terrain = streamer.terrain();
        let globe = terrain.globe();
        let single = |way: Vector| way.map(|axis| axis as f32);
        let [right, above, ahead] = [camera.right(), camera.above, camera.ahead].map(single);

        // Close to the ground, what has not loaded yet stays black: nothing there is smooth.
        let [lowest, highest] = terrain.range();
        let is_smooth = !streamer.is_covered() && streamer.camera()[1] > highest;
        let ground = Ground {
            radius: globe.distance(if is_smooth { terrain.middle() } else { lowest }),
            is_lit: is_smooth,
        };
        let (ball_count, balls) = sky::balls(sky, ground, camera, image);
        let eyes = ground::eyes(globe, streamer.map(), streamer.camera(), camera.position);
        let (face, _) = globe.column(unit(camera.position));
        let (own_column, own_cell) =
            ground::own_column(streamer.cut(), face, &eyes[face.index() * FACE_EYES]);
        let [columns, known, placed, ground_blocks, tiles_ground] = shown.addresses;
        Self {
            right: right.map(|axis| axis * half_width),
            // Beyond that, squares of it would not fit into 32 bits, and there is nothing to be seen.
            distance: distance.min(1e18) as f32,
            up: above.map(|axis| axis * half_height),
            pixel: 2.0 * half_height / image[1] as f32,
            forward: ahead,
            roughness: terrain.whole_roughness(),
            sun: single(sky.sun),
            broadest_waves: terrain.waves(terrain.levels() - 1),
            camera: single(camera.position),
            column_count: shown.columns,
            place: camera
                .position
                .map(|axis| (axis * PLACE_SCALE).round() as i64),
            columns,
            known,
            placed,
            ground_blocks,
            tiles_ground,
            own_column,
            own_cell,
            edge: globe.edge as i32,
            image: image.map(|axis| axis as f32),
            sides: ground::sides(),
            eyes,
            waves: std::array::from_fn(|level| terrain.waves(level as u32)),
            known_places: shown.known,
            ball_count,
            balls,
            dots,
            star_axes: star_axes(camera, image[1]),
            wisps: glow.wisps,
            galaxy_count: glow.count,
            host: glow.host,
            smallest_galaxy: glow.smallest,
            galaxies: *glow.galaxies,
            gas_roots: glow.roots,
            gas_bricks: gas[0],
            tiles_gas: gas[1],
            pieces: gas[2],
            scales,
        }
    }
}

/// The camera's directions to the right, down, and ahead. The first two are as long as something as
/// far away as wide has pixels in an image of that height.
fn star_axes(camera: &Camera, height: u32) -> [[f32; 3]; 3] {
    let focal = 0.5 * f64::from(height) / f64::from(camera.half_height());
    let [right, above, ahead] = [camera.right(), camera.above, camera.ahead];
    [
        right.map(|axis| (axis * focal) as f32),
        above.map(|axis| (-axis * focal) as f32),
        ahead.map(|axis| axis as f32),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, Field, fields};

    #[test]
    fn the_uniform_matches_the_shaders() {
        let mut frame = fields!(
            FrameUniform: right, distance, up, pixel, forward, roughness, sun, broadest_waves,
            camera, column_count, place, columns, known, placed, ground_blocks, tiles_ground,
            own_column, own_cell, edge, image, sides, eyes, waves, known_places, ball_count, balls,
            dots, star_axes, wisps, galaxy_count, host, smallest_galaxy, galaxies, gas_roots,
            gas_bricks, tiles_gas, pieces, scales
        );
        frame.push(Field {
            name: "jobs".to_owned(),
            offset: JOBS_OFFSET,
            element: "struct",
        });
        assert_eq!(glsl::layout("Frame"), (frame, JOBS_OFFSET));
        glsl::assert_constants(&[("level_count", LEVELS as f64), ("place_scale", PLACE_SCALE)]);
    }
}
