//! How a cloud splits into smaller ones, and these into even smaller ones, down to any size.
//!
//! Gas in space has structure of every size, and that of one size looks like that of any other. So one
//! cube of numbers tells how clouds split on five sizes, each half as large as the one before. The same
//! cube, 32 times smaller, tells how the smallest of these split further, and so on.

use crate::{
    anatomy::half,
    swirls::{EDGE, Swirl, TURN, around, coarser_cubes, noise, usual},
    vector::{Vector, dot},
};
use std::sync::LazyLock;

/// The largest clouds of the cube are an edge divided by that wide. The smallest are two texels wide.
const LARGEST: usize = 4;
/// By how much less the gas that a line of sight meets differs between places that are twice as close.
/// From 50 parsecs down to a hundredth of one, that is the same in real clouds, by Miville-Deschênes and
/// others, "Probing interstellar turbulence in cirrus with deep optical imaging", 2016.
const GAIN: f64 = 0.73;
/// By how many texels clouds are drawn out along swirls, which makes threads of them.
const DRAWN: f32 = 5.0;

/// How many parsecs the cube is wide for the largest clouds, by how much smaller it is for each further
/// size, and how many of them there are.
const WIDTH: f64 = 1600.0;
const SPLIT: f64 = 32.0;
pub const SIZES: usize = 6;

/// Where a place in a galaxy, in parsecs along its axes, is in the cubes of all sizes, in widths of these.
/// Shaders have no numbers that are exact enough to find that out. O(SIZES).
pub fn places(place: Vector) -> [[f32; 3]; SIZES] {
    let turned = TURN.map(|axis| dot(axis, place));
    std::array::from_fn(|size| {
        let width = WIDTH / SPLIT.powi(size as i32);
        turned.map(|way| (way / width).rem_euclid(1.0) as f32)
    })
}

/// The levels of the cube, as [`Swirl`]s: a way for each place, and the power of e of how much gas is
/// there. All have a mean of zero and a mean square of one.
pub static WISPS: LazyLock<Vec<Vec<Swirl>>> = LazyLock::new(|| {
    let parts = std::thread::scope(|scope| {
        [5, 6, 7, 8]
            .map(|seed| {
                let gain = if seed == 5 { GAIN } else { 0.4 };
                scope.spawn(move || noise::<3>(EDGE, LARGEST, gain, seed))
            })
            .map(|part| part.join().expect("noise is only arithmetic"))
    });
    let [amounts, ways @ ..] = &parts;
    let ways = around(ways);
    let mut drawn: Vec<_> = (ways.iter().enumerate())
        .map(|(index, way)| {
            let place = [index % EDGE, index / EDGE % EDGE, index / (EDGE * EDGE)];
            let from = std::array::from_fn(|axis| place[axis] as f32 + DRAWN * way[axis]);
            between(amounts, from)
        })
        .collect();
    usual(&mut drawn);
    let texels = ways.iter().zip(drawn);
    let finest = texels.map(|([x, y, z], amount)| [*x, *y, *z, amount]);
    let levels = coarser_cubes(finest.collect());
    (levels.iter())
        .map(|level| level.iter().map(|swirl| swirl.map(half)).collect())
        .collect()
});

/// What a cube of numbers that repeats has between eight of them. O(1).
fn between(values: &[f32], place: [f32; 3]) -> f32 {
    let first = place.map(f32::floor);
    let [x, y, z] = [0, 1, 2].map(|axis| {
        let first = first[axis] as i64;
        [first, first + 1].map(|step| step.rem_euclid(EDGE as i64) as usize)
    });
    let share: [f32; 3] = std::array::from_fn(|axis| place[axis] - first[axis]);
    let mix = |from: f32, to: f32, share: f32| from + (to - from) * share;
    let row = |y: usize, z: usize| {
        let row = &values[(z * EDGE + y) * EDGE..];
        mix(row[x[0]], row[x[1]], share[0])
    };
    let [near, far] = z.map(|z| mix(row(y[0], z), row(y[1], z), share[1]));
    mix(near, far, share[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{anatomy::whole, glsl};

    #[test]
    fn wisps_match_the_shaders() {
        glsl::assert_constants(&[
            ("wisps_texels", EDGE as f64),
            ("wisps_largest", LARGEST as f64),
            ("wisps_gain", GAIN),
            ("wisps_width", WIDTH),
            ("wisps_split", SPLIT),
            ("wisps_sizes", SIZES as f64),
        ]);
    }

    #[test]
    fn there_is_as_much_gas_as_before() {
        for (level, expected) in WISPS.iter().zip(glsl::constant_array("wisps_squares")) {
            let amounts = level.iter().map(|texel| f64::from(whole(texel[3])));
            let count = level.len() as f64;
            let mean = amounts.clone().sum::<f64>() / count;
            let square = amounts.map(|amount| amount * amount).sum::<f64>() / count;
            assert!(
                mean.abs() < 2e-3 && (square - expected).abs() < 1e-2,
                "{mean} {square}, not {expected}"
            );
        }
        assert_eq!(WISPS.len(), glsl::constant_array("wisps_squares").len());
    }
}
