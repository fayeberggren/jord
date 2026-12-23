//! How uneven the disc of every galaxy is, in more detail than its map shows.
//!
//! A map only knows what is above and below each place. Without anything else, a cloud on it would be
//! an upright column in space. So everything in a disc is moved a little in each direction, by noise
//! that also differs with the height. This gives clouds ragged edges and makes them different shapes
//! from each side. Dust also has denser and thinner places, for the same reason.

use crate::{
    anatomy::{half, whole},
    random::Random,
    vector::{Vector, dot},
};
use std::sync::LazyLock;

/// Along each axis, by how much something is moved, relative to [`REACH`], and how much denser than the
/// mean dust is there. Each is a number of 16 bits, as [`half`] makes them.
pub type Swirl = [u16; 4];
/// Texels along each edge of the cube.
pub const EDGE: usize = 128;
/// How many parsecs the cube is wide, after which it repeats, and by how many something is usually moved
/// along each axis, both in a disc as thick as around the sun.
const WIDTH: f64 = 1700.0;
const REACH: f64 = 45.0;
/// Nothing is moved by more than so many times that along any axis.
const MOST: f32 = 3.0;
/// The cube is turned, so that rows of the same swirls do not lie in the disc.
pub const TURN: [Vector; 3] = [[0.6, -0.8, 0.0], [0.48, 0.36, -0.8], [0.64, 0.48, 0.6]];

pub static SWIRLS: LazyLock<Swirls> = LazyLock::new(Swirls::new);
/// A cube of swirls that repeats. The first level has the finest texels, and those of each further one are
/// twice as wide.
pub struct Swirls {
    pub levels: Vec<Vec<Swirl>>,
    /// By how many parsecs anything is moved at most, in a disc as thick as around the sun, and by how many
    /// more or less than something else that is one parsec away.
    pub furthest: f64,
    pub steepest: f64,
}
impl Swirls {
    /// O(texels).
    fn new() -> Self {
        /// How strong the noise is that swirls go around, for each time that it is half as large. As that
        /// makes it twice as steep, swirls half as large move things by twice that share.
        const LESS_MOVED: f64 = 0.21;
        /// How uneven dust is, and by how much less clouds half as large add to that.
        const ROUGHNESS: f32 = 0.95;
        const LESS_ROUGH: f64 = 0.75;
        let mut parts = std::thread::scope(|scope| {
            [1, 2, 3, 4]
                .map(|seed| {
                    // What is much larger would show that it repeats.
                    let (largest, gain) = if seed == 1 {
                        (16, LESS_ROUGH)
                    } else {
                        (4, LESS_MOVED)
                    };
                    scope.spawn(move || noise::<3>(EDGE, largest, gain, seed))
                })
                .map(|part| part.join().expect("noise is only arithmetic"))
        });
        let [dust, ways @ ..] = &mut parts;
        for dust in dust.iter_mut() {
            *dust = (ROUGHNESS * *dust).exp();
        }
        let mean = dust.iter().sum::<f32>() / dust.len() as f32;
        for dust in dust.iter_mut() {
            *dust /= mean;
        }
        let ways = around(&*ways);
        let finest: Vec<_> = (ways.iter().zip(&*dust))
            .map(|([x, y, z], dust)| [*x, *y, *z, *dust])
            .collect();
        let square = |swirl: &[f32; 4]| swirl[..3].iter().map(|way| way * way).sum::<f32>();
        let furthest = finest.iter().map(square).fold(0.0, f32::max);
        let furthest = f64::from(furthest).sqrt() * REACH;
        let steepest = steepest(&finest) * REACH * EDGE as f64 / WIDTH;
        let levels = coarser_cubes(finest);
        Self {
            furthest,
            steepest,
            levels: (levels.iter())
                .map(|level| level.iter().map(|swirl| swirl.map(half)).collect())
                .collect(),
        }
    }
    /// Where on the map of a disc that is so thick, relative to around the sun, everything is that is at
    /// some place. O(1).
    pub fn moved(&self, place: Vector, thickness: f64) -> Vector {
        let scale = EDGE as f64 / (WIDTH * thickness);
        let texel = TURN.map(|axis| dot(axis, place) * scale - 0.5);
        let first = texel.map(|way| way.floor() as i64);
        let shares: [f64; 3] = std::array::from_fn(|axis| texel[axis] - first[axis] as f64);
        let mut way = [0.0; 3];
        for corner in 0..8 {
            let step = [corner & 1, corner >> 1 & 1, corner >> 2];
            let [x, y, z] = std::array::from_fn(|axis| {
                (first[axis] + step[axis]).rem_euclid(EDGE as i64) as usize
            });
            let share: f64 = (0..3)
                .map(|axis| {
                    if step[axis] == 1 {
                        shares[axis]
                    } else {
                        1.0 - shares[axis]
                    }
                })
                .product();
            let swirl = &self.levels[0][(z * EDGE + y) * EDGE + x];
            for (way, part) in way.iter_mut().zip(swirl) {
                *way += share * f64::from(whole(*part));
            }
        }
        std::array::from_fn(|axis| place[axis] + REACH * thickness * way[axis])
    }
}
/// Ways around three fields of numbers, which are the axes along which these grow least: the curl. What
/// moves along them never gathers anywhere, so there is as much of everything as before. The mean square
/// along each axis is one. O(texels).
pub fn around(fields: &[Vec<f32>]) -> Vec<[f32; 3]> {
    let way = |index: usize| -> [f32; 3] {
        let place = [index % EDGE, index / EDGE % EDGE, index / (EDGE * EDGE)];
        // By how much a field grows along an axis.
        let change = |field: usize, axis: usize| {
            let [after, before] = [1, EDGE - 1].map(|step| {
                let mut place = place;
                place[axis] = (place[axis] + step) % EDGE;
                fields[field][(place[2] * EDGE + place[1]) * EDGE + place[0]]
            });
            after - before
        };
        std::array::from_fn(|axis| {
            let [next, last] = [(axis + 1) % 3, (axis + 2) % 3];
            change(last, next) - change(next, last)
        })
    };
    let mut ways: Vec<_> = (0..EDGE.pow(3)).map(way).collect();
    let square = |way: &[f32; 3]| way.iter().map(|way| way * way).sum::<f32>() / 3.0;
    let usual = (ways.iter().map(square).sum::<f32>() / ways.len() as f32).sqrt();
    for way in ways.iter_mut().flatten() {
        *way = (*way / usual).clamp(-MOST, MOST);
    }
    ways
}
/// The most by which the ways of texels next to each other differ, as a length. O(texels).
fn steepest(swirls: &[[f32; 4]]) -> f64 {
    let change = |index: usize| -> f32 {
        let place = [index % EDGE, index / EDGE % EDGE, index / (EDGE * EDGE)];
        let along = |axis: usize| -> f32 {
            let mut next = place;
            next[axis] = (next[axis] + 1) % EDGE;
            let next = swirls[(next[2] * EDGE + next[1]) * EDGE + next[0]];
            (0..3)
                .map(|way| (next[way] - swirls[index][way]).powi(2))
                .sum()
        };
        (0..3).map(along).sum()
    };
    let most = (0..swirls.len()).map(change).fold(0.0, f32::max);
    // Between texels, changes along each axis are means of those at four edges.
    f64::from(most).sqrt() * 3f64.sqrt()
}

/// A square or a cube of numbers that repeats beyond its edges: noise of every size from the edge
/// divided by `largest` down to a few entries, with a mean of zero and a mean square of one. Each halving
/// of the size makes it `gain` times as strong. O(entries).
pub fn noise<const AXES: usize>(edge: usize, largest: usize, gain: f64, seed: u64) -> Vec<f32> {
    /// Of what is smaller than so many entries, nothing would be left between them.
    const SMALLEST: usize = 2;
    let mut random = Random::new(&[seed]);
    let mut size = largest;
    let mut values = vec![0.0f32; largest.pow(AXES as u32)];
    let mut strength = 1.0;
    loop {
        if size * SMALLEST <= edge {
            for value in &mut values {
                *value += (strength * (random.share() + random.share() - 1.0)) as f32;
            }
        }
        if size == edge {
            break;
        }
        for axis in 0..AXES {
            values = widened(&values, size, axis);
        }
        size *= 2;
        strength *= gain;
    }
    usual(&mut values);
    values
}
/// Gives numbers a mean of zero and a mean square of one. O(entries).
pub fn usual(values: &mut [f32]) {
    let count = values.len() as f32;
    let mean = values.iter().sum::<f32>() / count;
    let square = (values.iter())
        .map(|value| (value - mean).powi(2))
        .sum::<f32>()
        / count;
    for value in values {
        *value = (*value - mean) / square.sqrt();
    }
}
/// Twice as many values along an axis, on smooth curves between the old ones. Those along the axes
/// before that one are there twice as often already. O(entries).
fn widened(values: &[f32], size: usize, axis: usize) -> Vec<f32> {
    // How far apart values next to each other along the axis are.
    let step = (2 * size).pow(axis as u32);
    let mut wide = vec![0.0; 2 * values.len()];
    for (wide, line) in
        (wide.chunks_exact_mut(2 * size * step)).zip(values.chunks_exact(size * step))
    {
        for (place, wide) in wide.chunks_exact_mut(step).enumerate() {
            let near = place / 2;
            let next = (near + size + place % 2 * 2 - 1) % size;
            let (near, next) = (&line[near * step..][..step], &line[next * step..][..step]);
            for ((wide, near), next) in wide.iter_mut().zip(near).zip(next) {
                *wide = 0.75 * near + 0.25 * next;
            }
        }
    }
    wide
}

/// A cube with texels that are twice as wide each time, down to a single one. O(texels).
pub fn coarser_cubes(finest: Vec<[f32; 4]>) -> Vec<Vec<[f32; 4]>> {
    let mut edge = EDGE;
    let mut levels = vec![finest];
    while edge > 1 {
        let (last, half) = (&levels[levels.len() - 1], edge / 2);
        let wide = |index: usize| {
            let [x, y, z] = [index % half, index / half % half, index / (half * half)];
            let part = |part: usize| {
                let [x, y, z] = [2 * x + part % 2, 2 * y + part / 2 % 2, 2 * z + part / 4];
                last[(z * edge + y) * edge + x]
            };
            std::array::from_fn(|value| {
                0.125 * (0..8).map(|corner| part(corner)[value]).sum::<f32>()
            })
        };
        let level = (0..half * half * half).map(wide).collect();
        levels.push(level);
        edge = half;
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{glsl, vector::length};

    #[test]
    fn swirls_match_the_shaders() {
        glsl::assert_constants(&[
            ("swirls_width", WIDTH),
            ("swirls_texels", EDGE as f64),
            ("swirls_reach", REACH),
        ]);
        // Matrices of shaders are written column by column.
        let turn = glsl::constant_vector("swirls_turn");
        for (index, part) in turn.into_iter().enumerate() {
            assert_eq!(part, TURN[index % 3][index / 3]);
        }
    }

    #[test]
    fn nothing_moves_far() {
        const THICKNESS: f64 = 0.7;
        let mut random = Random::new(&[5]);
        let (mut sum, mut mean) = (0.0, [0.0; 3]);
        for _ in 0..10_000 {
            let place = [(); 3].map(|()| 1e5 * (random.share() - 0.5));
            let within = 1000f64.powf(random.share());
            let beside = place.map(|axis| axis + within * (random.share() - 0.5));
            let [moved, other] = [place, beside].map(|place| SWIRLS.moved(place, THICKNESS));
            let apart =
                [0, 1, 2].map(|axis| (moved[axis] - place[axis]) - (other[axis] - beside[axis]));
            assert!(
                length(apart) <= SWIRLS.steepest * within,
                "{within}: {apart:?}"
            );
            let way = [0, 1, 2].map(|axis| moved[axis] - place[axis]);
            let far = length(way);
            assert!(far <= SWIRLS.furthest * THICKNESS * 1.001, "{far}");
            sum += far * far;
            mean = [0, 1, 2].map(|axis| mean[axis] + way[axis] / 10_000.0);
        }
        // The same along each axis, and as often to one side as to the other.
        let usual = (sum / 30_000.0).sqrt() / (THICKNESS * REACH);
        assert!((0.8..1.1).contains(&usual), "{usual}");
        assert!(length(mean) < 0.1 * THICKNESS * REACH, "{mean:?}");
    }

    #[test]
    fn noise_is_even_and_repeats() {
        const EDGE: usize = 256;
        let values = noise::<2>(EDGE, 16, 0.6, 3);
        let mean = |values: &[f32]| values.iter().sum::<f32>() / values.len() as f32;
        assert!(mean(&values).abs() < 1e-4);
        let squares: Vec<_> = values.iter().map(|value| value * value).collect();
        assert!((mean(&squares) - 1.0).abs() < 1e-3);
        // Rows next to each other are alike, and the last one is next to the first.
        let apart = |a: usize, b: usize| {
            let way = |x: usize| (values[EDGE * a + x] - values[EDGE * b + x]).abs();
            mean(&(0..EDGE).map(way).collect::<Vec<_>>())
        };
        let seam = apart(EDGE - 1, 0);
        assert!(seam < 2.0 * apart(20, 21) && seam < 0.5 * apart(0, EDGE / 2));
    }
}
