//! The voxels of galaxies: gas, dust, and the light of all stars that are not drawn one by one.
//!
//! The graphics card makes and keeps them, as `shaders/gas.glsl` says. Here is only which galaxies have any.
//! The layouts match the shaders.

use crate::{
    gpu::{Buffer, Gpu, Image, Result, View},
    population::PARSEC,
    universe::Location,
};
use ash::vk;
use std::sync::Arc;

/// Bricks that there is room for, and how many of them lie next to each other in their image, which has two for each. Each
/// has so many samples along an edge.
pub const BRICKS: u32 = 1 << 16;
const ACROSS: [u32; 3] = [64, 32, 64];
const SAMPLES: u32 = 9;
/// Entries of the table in which bricks are found by where they are.
const PLACES: usize = 2 * BRICKS as usize;
/// Bricks that a frame makes at most, and again as many that have changed.
const REQUESTS: usize = 2048;
/// Cells of the image that each have a list of the bricks in front of them, and places in each of these lists.
const CELLS: usize = 64;
const IN_CELL: usize = 1 << 14;
/// How many times as much as usual has to be lost before there is a brick, in the first frame. Dense places end there, so no
/// frame at the start draws much more than it has time for.
const STRICTNESS: f32 = 10.0;
/// Binary logarithm of steps along the smallest bricks. Those of level n are 2^n times as wide.
const SMALLEST: u32 = 31;
/// Galaxies that have voxels at once.
pub const ROOTS: usize = crate::glow::MOST_GALAXIES;

/// One brick. Bricks belong to the graphics card, so only the size counts here.
#[repr(C)]
#[derive(Clone, Copy)]
struct Brick([u32; 65]);
/// What drawing its voxels takes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Drawn([u32; 54]);
/// One of these places.
#[repr(C)]
#[derive(Clone, Copy)]
struct InCell([u32; 3]);
/// What comes before the bricks in their buffer.
#[repr(C)]
struct State {
    groups: [u32; 3],
    new_count: u32,
    free_count: u32,
    request_count: u32,
    stale_count: u32,
    strictness: f32,
    drawn_count: u32,
    changed_count: u32,
    is_unfinished: u32,
    shown_count: u32,
    shown_light: u32,
    mean_light: f32,
    most_found: u32,
    in_cell: [u32; CELLS],
    requests: [u32; REQUESTS],
    stale: [u32; REQUESTS],
    free: [u32; BRICKS as usize],
}

/// The largest brick of a galaxy, as the shaders read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Root {
    /// Its place among the galaxies of the frame.
    pub galaxy: u32,
    /// Zero without any, and another number for each galaxy that takes its place.
    pub life: u32,
    /// What the galaxy looks like.
    pub version: u32,
    /// How many powers of two wider it is than the smallest bricks.
    pub level: u32,
    pub brightness: [f32; 3],
    pub exposure: f32,
}
/// Which galaxy has which place for its largest brick.
#[derive(Debug)]
pub struct Roots {
    seeds: [Option<u64>; ROOTS],
    lives: [u32; ROOTS],
}
impl Default for Roots {
    fn default() -> Self {
        Self {
            seeds: [None; ROOTS],
            lives: [0; ROOTS],
        }
    }
}
impl Roots {
    /// Keeps the places of galaxies that are still there, and gives the others free ones.
    /// O(places * galaxies).
    pub fn follow(&mut self, seeds: impl Iterator<Item = u64> + Clone) -> Vec<usize> {
        for seed in &mut self.seeds {
            *seed = seed.filter(|known| seeds.clone().any(|seed| seed == *known));
        }
        let place = |seed: u64| {
            let known = self.seeds.iter().position(|known| *known == Some(seed));
            known.unwrap_or_else(|| {
                let free = (self.seeds.iter().position(Option::is_none))
                    .expect("there are as many places as galaxies");
                self.seeds[free] = Some(seed);
                self.lives[free] += 1;
                free
            })
        };
        seeds.clone().map(place).collect()
    }
    /// The largest brick at a place, for a galaxy with nothing further than some parsecs from its middle.
    pub fn root(&self, place: usize, bounds: f64) -> Root {
        Root {
            life: self.lives[place],
            level: level(bounds),
            ..Root::default()
        }
    }
}
/// How many powers of two wider than the smallest ones a brick has to be to hold a ball of some parsecs. O(1).
fn level(bounds: f64) -> u32 {
    (2.0 * bounds * PARSEC).log2().ceil() as u32 + 32 - SMALLEST
}
/// The way of the camera from the lowest corner of the largest brick of a galaxy, in steps of 2^-32 metres
/// along each axis: numbers of 128 bits. O(1).
pub fn from_corner(camera: Location, middle: Location, bounds: f64) -> [[u32; 4]; 3] {
    let corner = middle.further(SMALLEST - 1 + level(bounds), [-1; 3]);
    camera
        .steps_from(corner)
        .map(|way| std::array::from_fn(|word| (way >> (32 * word)) as u32))
}

/// All bricks.
pub struct Gas {
    /// Declared before the image, so that it goes first.
    pub read: View,
    pub image: Image,
    pub buffer: Buffer,
    pub roots: Roots,
}
impl Gas {
    /// Without any brick yet. O(bricks).
    pub fn new(gpu: &Arc<Gpu>) -> Result<Self> {
        let [width, height, depth] = ACROSS.map(|bricks| bricks * SAMPLES);
        let extent = vk::Extent3D {
            width,
            height,
            depth,
        };
        let (image, read) = Image::read_decoded(gpu, extent)?;
        let each = size_of::<Brick>() + size_of::<Drawn>();
        let bytes = size_of::<State>()
            + BRICKS as usize * each
            + PLACES * size_of::<u32>()
            + CELLS * IN_CELL * size_of::<InCell>();
        let buffer = Buffer::zeroed(gpu, bytes as u64)?;
        // Brick zero stands for none, and the largest ones have places of their own.
        let free: Vec<_> = (1 + ROOTS as u32..BRICKS).collect();
        // SAFETY: nothing uses the buffer yet.
        unsafe {
            let count = std::mem::offset_of!(State, free_count);
            buffer.write(count, &[free.len() as u32]);
            buffer.write(std::mem::offset_of!(State, strictness), &[STRICTNESS]);
            buffer.write(std::mem::offset_of!(State, free), &free);
        }
        Ok(Self {
            read,
            image,
            buffer,
            roots: Roots::default(),
        })
    }
    /// Whether another frame of the same view would differ from the last one. Asked for only once that has
    /// finished. O(1).
    pub fn is_unfinished(&self) -> bool {
        let place = std::mem::offset_of!(State, is_unfinished);
        // SAFETY: the buffer is mapped and begins with the state.
        unsafe {
            self.buffer
                .mapped
                .byte_add(place)
                .cast::<u32>()
                .read_volatile()
                != 0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, fields};

    #[test]
    fn bricks_match_the_shaders() {
        glsl::assert_constants(&[
            ("brick_samples", SAMPLES.into()),
            ("most_bricks", BRICKS.into()),
            ("smallest_brick", SMALLEST.into()),
            ("most_requests", REQUESTS as f64),
            ("cells", CELLS as f64),
            ("most_in_cell", IN_CELL as f64),
        ]);
        assert_eq!(2 * BRICKS, ACROSS.iter().product());
        let mut state = glsl::layout("Gas").0;
        // The bricks follow in the same buffer.
        let rest = state.split_off(
            state
                .iter()
                .position(|field| field.name == "bricks")
                .unwrap(),
        );
        assert_eq!(rest[0].offset, size_of::<State>());
        let expected = fields!(
            State: groups, new_count, free_count, request_count, stale_count, strictness, drawn_count,
            changed_count, is_unfinished, shown_count, shown_light, mean_light, most_found, in_cell, requests, stale, free
        );
        assert_eq!(state, expected);
        assert_eq!(glsl::layout("Brick").1, size_of::<Brick>());
        assert_eq!(glsl::layout("Drawn").1, size_of::<Drawn>());
        assert_eq!(glsl::layout("InCell").1, size_of::<InCell>());
        let (fields, size) = glsl::layout("GasRoot");
        let root = fields!(Root: galaxy, life, version, level, brightness, exposure);
        assert_eq!((fields, size), (root, size_of::<Root>()));
    }

    #[test]
    fn galaxies_keep_their_places() {
        let mut roots = Roots::default();
        let first = roots.follow([5, 6, 7].into_iter());
        let lives = roots.lives;
        let second = roots.follow([7, 8, 5].into_iter());
        assert_eq!([second[0], second[2]], [first[2], first[0]]);
        assert_eq!(roots.lives[first[2]], lives[first[2]]);
        // The new one takes the place of the one that has gone, as another galaxy.
        assert_eq!(second[1], first[1]);
        assert_eq!(roots.lives[second[1]], lives[first[1]] + 1);
    }

    #[test]
    fn a_galaxy_fits_into_its_largest_brick() {
        let middle = Location::default();
        for bounds in [30.0, 5e3, 1.3e5] {
            let wide = 2f64.powi(level(bounds) as i32 - 1);
            assert!((1.0..2.0).contains(&(wide / (2.0 * bounds * PARSEC))));
            // The middle is half of that away from the corner.
            let way = from_corner(middle, middle, bounds).map(|way| {
                (0..4).fold(0.0, |sum, word| {
                    sum + f64::from(way[word]) * 2f64.powi(32 * (word as i32 - 1))
                })
            });
            assert_eq!(way, [0.5 * wide; 3]);
        }
    }
}
