//! The voxels of galaxies: gas, dust, and the light of all stars that are not drawn one by one.
//!
//! The graphics card makes and keeps them, as `shaders/gas.glsl` says. Here is only which galaxies have any.
//! The layouts match the shaders.

use crate::{
    gpu::{Buffer, Gpu, Image, Result, View},
    population::PARSEC,
    universe::Location,
    vector::Vector,
};
use ash::vk;
use std::{collections::BTreeMap, sync::Arc};

/// Bricks that there is room for, and how many of them lie next to each other in the layers of their image, which has two for
/// each. Each has so many samples along both short edges, in so many layers.
pub const BRICKS: u32 = 1 << 15;
const ACROSS: [u32; 3] = [64, 32, 32];
const SAMPLES: u32 = 9;
const SLABS: u32 = 8;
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
/// Grids lean by so many different amounts along each of the two axes across them, for each of the three axes.
const LEANS: u32 = 4;
pub const GRIDS: u32 = 3 * LEANS * LEANS;
/// How much further aside than rays go there are bricks, for each step along a grid.
const BEYOND: f64 = 0.0625;
/// Grids that have voxels at once, of all galaxies together.
pub const ROOTS: usize = 512;

/// One brick. Bricks belong to the graphics card, so only the size counts here.
#[repr(C)]
#[derive(Clone, Copy)]
struct Brick([u32; 68]);
/// What drawing its voxels takes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Drawn([u32; 48]);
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

/// The largest brick of a grid of a galaxy, as the shaders read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Root {
    /// The place of the galaxy among those of the frame.
    pub galaxy: u32,
    /// Zero without any, and another number for each grid that takes its place.
    pub life: u32,
    /// What the galaxy looks like.
    pub version: u32,
    /// How many powers of two wider it is than the smallest bricks.
    pub level: u32,
    pub brightness: [f32; 3],
    pub exposure: f32,
    pub grid: u32,
    /// The camera's way from its corner.
    pub corner: [[u32; 4]; 3],
}
/// Which grid of the galaxy with which seed has which place for its largest brick.
#[derive(Debug)]
pub struct Roots {
    places: BTreeMap<(u64, u32), Place>,
    free: Vec<usize>,
    lives: [u32; ROOTS],
    frame: u64,
}
#[derive(Debug)]
struct Place {
    index: usize,
    /// The last frame that it was needed in.
    needed: u64,
}
impl Default for Roots {
    fn default() -> Self {
        Self {
            places: BTreeMap::new(),
            free: (0..ROOTS).rev().collect(),
            lives: [0; ROOTS],
            frame: 0,
        }
    }
}
impl Roots {
    /// Keeps the places of grids that are still needed, and gives the others free ones: their place and life, in the same
    /// order. Those that there is no place for are left out. O(grids * log places).
    pub fn follow(&mut self, grids: &[(u64, u32)]) -> Vec<(usize, u32)> {
        let grids = &grids[..grids.len().min(ROOTS)];
        self.frame += 1;
        for grid in grids {
            if let Some(place) = self.places.get_mut(grid) {
                place.needed = self.frame;
            }
        }
        self.places.retain(|_, place| {
            let stays = place.needed == self.frame;
            if !stays {
                self.free.push(place.index);
            }
            stays
        });
        let place_of = |grid: &(u64, u32)| {
            let place = self.places.entry(*grid).or_insert_with(|| {
                let index = (self.free.pop()).expect("there are as many places as grids");
                self.lives[index] += 1;
                Place {
                    index,
                    needed: self.frame,
                }
            });
            (place.index, self.lives[place.index])
        };
        grids.iter().map(place_of).collect()
    }
}
/// The axes in the order that a grid has them in: the two across it, and then its own. O(1).
fn turned<T: Copy>(way: [T; 3], grid: u32) -> [T; 3] {
    let [x, y, z] = way;
    match grid / (LEANS * LEANS) {
        0 => [y, z, x],
        1 => [z, x, y],
        _ => way,
    }
}
/// How many steps aside a grid leans along both axes across it for each `LEANS` steps along its own. O(1).
fn leans(grid: u32) -> [i32; 2] {
    [grid % LEANS, grid / LEANS % LEANS].map(|number| 2 * number as i32 + 1 - LEANS as i32)
}
/// The grids that rays to a ball may be closest to, by the way to its middle from the camera, for an image whose pixels
/// are so many steps wide for each step ahead. O(grids).
pub fn grids_towards(way: Vector, radius: f64, pixel: f64) -> impl Iterator<Item = u32> {
    // As in `steepest` of `gas.glsl`.
    let beside = (24.0 * pixel).min(0.25);
    let steepest = 1.0 / f64::from(LEANS) + 2.0 * beside / (1.0 - beside) + BEYOND;
    (0..GRIDS).filter(move |grid| {
        let way = turned(way, *grid);
        let lean = leans(*grid).map(|lean| f64::from(lean) / f64::from(LEANS));
        // Rays go along the grid or against it. In both of these directions, they stay between four planes.
        [1.0, -1.0].into_iter().any(|side| {
            let deep = side * way[2];
            deep >= -radius
                && (0..2).all(|edge| {
                    let aside = side * way[edge];
                    let (least, most) = (lean[edge] - steepest, lean[edge] + steepest);
                    aside - most * deep <= radius * most.hypot(1.0)
                        && least * deep - aside <= radius * least.hypot(1.0)
                })
        })
    })
}
/// How many powers of two wider than the smallest ones a brick has to be to hold a ball of some parsecs. As it leans by up
/// to three steps aside for four along it, the ball is up to 5/4 as wide there. O(1).
fn level(bounds: f64) -> u32 {
    (2.5 * bounds * PARSEC).log2().ceil() as u32 + 32 - SMALLEST
}
impl Root {
    /// The one of a galaxy with nothing further than some parsecs from its middle. It is wide enough and much longer than
    /// necessary, so the galaxy is where it begins. O(1).
    pub fn new(grid: u32, camera: Location, middle: Location, bounds: f64) -> Self {
        let level = level(bounds);
        let [x, y, z] = turned(camera.steps_from(middle), grid);
        let [lean_x, lean_y] = leans(grid).map(i128::from);
        let half = 1 << (SMALLEST + level - 1);
        let way = [
            x - lean_x * z / i128::from(LEANS),
            y - lean_y * z / i128::from(LEANS),
            z,
        ];
        Self {
            level,
            grid,
            corner: way.map(|way| std::array::from_fn(|word| ((way + half) >> (32 * word)) as u32)),
            ..Self::default()
        }
    }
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
        let [across, down, behind] = ACROSS;
        let extent = vk::Extent2D {
            width: across * SAMPLES,
            height: down * SAMPLES,
        };
        let (image, read) = Image::read_decoded(gpu, extent, behind * SLABS)?;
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
    use std::collections::BTreeSet;

    #[test]
    fn bricks_match_the_shaders() {
        glsl::assert_constants(&[
            ("brick_samples", SAMPLES.into()),
            ("slabs", SLABS.into()),
            ("leans", LEANS.into()),
            ("beyond", BEYOND),
            ("most_roots", ROOTS as f64),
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
        let root = fields!(Root: galaxy, life, version, level, brightness, exposure, grid, corner);
        assert_eq!((fields, size), (root, size_of::<Root>()));
    }

    #[test]
    fn grids_keep_their_places() {
        let mut roots = Roots::default();
        let first = roots.follow(&[(5, 0), (6, 0), (6, 1)]);
        let second = roots.follow(&[(6, 1), (7, 1), (5, 0)]);
        assert_eq!([second[0], second[2]], [first[2], first[0]]);
        // The new one takes the place of the one that has gone, as another one.
        assert_eq!(second[1], (first[1].0, first[1].1 + 1));
        // None gets a place that another one has.
        let many: Vec<_> = (0..2 * ROOTS as u32).map(|grid| (7, grid)).collect();
        let places = roots.follow(&many).into_iter().map(|(place, _)| place);
        assert_eq!(places.collect::<BTreeSet<_>>().len(), ROOTS);
    }

    #[test]
    fn a_galaxy_fits_into_its_largest_bricks() {
        let middle = Location::default();
        let bounds = 1.3e5;
        for grid in 0..GRIDS {
            for direction in [[1.0, 0.0, 0.0], [0.6, 0.0, 0.8], [-0.48, 0.64, -0.6]] {
                let camera = middle.beside(direction.map(|part: f64| part * bounds * PARSEC));
                let root = Root::new(grid, camera, middle, bounds);
                let wide = 2f64.powi(root.level as i32 - 1);
                for way in root.corner {
                    let way = (0..4).fold(0.0, |sum, word| {
                        sum + f64::from(way[word]) * 2f64.powi(32 * (word as i32 - 1))
                    });
                    assert!((0.0..=1.0).contains(&(way / wide)));
                }
            }
        }
    }

    #[test]
    fn rays_find_a_grid_that_is_there() {
        let pixel = 1e-3;
        for way in [
            [1.0, 0.1, 0.2],
            [-0.9, 0.7, 1.0],
            [0.3, -2.0, 0.29],
            [1.0, 1.0, 1.0],
        ] {
            let grids: Vec<_> = grids_towards(way, 0.0, pixel).collect();
            assert!((1..=8).contains(&grids.len()));
            assert!(grids.iter().any(|grid| {
                let [x, y, z] = turned(way, *grid);
                let [lean_x, lean_y] = leans(*grid).map(|lean| f64::from(lean) / 4.0);
                (x / z - lean_x).abs() <= 0.25 && (y / z - lean_y).abs() <= 0.25
            }));
        }
        assert_eq!(
            grids_towards([0.1, 0.0, 0.0], 1.0, pixel).count(),
            GRIDS as usize
        );
    }
}
