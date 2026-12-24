//! Where a galaxy has its stars, its gas, and its dust.
//!
//! A map of the disc as seen from above holds everything that has no simple shape: how many old and
//! young stars there are, how much dust, and how much hydrogen shines. [`Clouds`] says how that comes
//! about. Both the stars and their glow follow the map. The rest is formulas of a [`Build`]. All
//! lengths are in parsecs, along the galaxy's axes from its middle, of which z leads out of the disc.
//! Everything turns from x towards minus y.

use crate::{
    galaxy::Build,
    groups::{
        Arms, Clouds, DISSOLVED, GAS_AROUND, Groups, Layer, SUN_BIRTHS, SUN_GAS, from_map, on_map,
        texel_middle,
    },
    stellar::Population,
    swirls::SWIRLS,
    vector::Vector,
};
use std::f64::consts::PI;

/// Texels along each edge of the map of the galaxy around the camera, and of one far away.
pub const MAP_EDGE: usize = 2048;
pub const SMALL_MAP_EDGE: usize = 512;

/// The two discs of old stars around the sun, by Bland-Hawthorn and Gerhard, "The Galaxy in Context",
/// 2016: how many of the stars around the sun belong to each, and how many parsecs further from the
/// plane there are e times fewer.
pub const DISCS: [[f64; 2]; 2] = [[0.96, 300.0], [0.04, 900.0]];
/// The same for young stars, by Bahcall and Soneira, "The Universe at Faint Magnitudes. I.", 1980.
pub const YOUNG_HEIGHT: f64 = 90.0;

impl Population {
    /// By how many parsecs above the plane of the disc there are e times fewer of its stars, around
    /// the sun.
    pub fn height(self) -> f64 {
        match self {
            Self::Old => DISCS[0][1],
            Self::Young => YOUNG_HEIGHT,
        }
    }
}

/// A map with texels that are wider and wider: a power of two each time, down to a single one.
/// `of_four` makes one of four. O(texels).
pub fn coarser<T: Copy>(finest: Vec<T>, of_four: impl Fn([T; 4]) -> T) -> Vec<Vec<T>> {
    let mut edge = finest.len().isqrt();
    let mut levels = vec![finest];
    while edge > 1 {
        let last = &levels[levels.len() - 1];
        let wide = |index: usize| {
            let [x, y] = [2 * (index % (edge / 2)), 2 * (index / (edge / 2))];
            of_four([(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| last[(y + j) * edge + x + i]))
        };
        let level = (0..edge * edge / 4).map(wide).collect();
        levels.push(level);
        edge /= 2;
    }
    levels
}

/// How much of everything is above and below a texel of the map, relative to the mean around the sun:
/// old stars, young ones, dust, and shining hydrogen. Each is a number of 16 bits, as [`half`] makes
/// them.
pub type Texel = [u16; 4];
/// The first of the 16 bits: whether the number is negative.
const SIGN: u16 = 1 << 15;
/// A number of 16 bits with 5 for the exponent. What is closer to zero than that can tell is zero. O(1).
pub fn half(value: f32) -> u16 {
    const LEAST: f32 = 6.103_515_6e-5;
    let size = value.abs();
    if size < LEAST {
        return 0;
    }
    let rounded = size.min(65_504.0).to_bits() + (1 << 12);
    let half = ((rounded >> 13) - ((127 - 15) << 10)).min(0x7bff) as u16;
    if value < 0.0 { half | SIGN } else { half }
}
/// The other way around. O(1).
pub fn whole(half: u16) -> f32 {
    let size = half & !SIGN;
    if size == 0 {
        return 0.0;
    }
    let whole = f32::from_bits((u32::from(size) << 13) + ((127 - 15) << 23));
    if half == size { whole } else { -whole }
}

/// Of [`profile`].
pub const PROFILE: usize = 16;

/// The share of the light of young stars that comes from those that [`Clouds`] follows.
const GATHERED: f32 = 0.85;

/// Everything about a galaxy.
#[derive(Debug)]
pub struct Anatomy {
    pub build: Build,
    /// The map, and the same with texels twice as wide each time.
    pub map: Vec<Vec<Texel>>,
    /// The stars that are not in the disc, gathered in swarms that are larger further out.
    pub swarms: Vec<Swarm>,
}
/// Stars that stand close together, seen from further away.
#[derive(Clone, Copy, Debug)]
pub struct Swarm {
    pub place: [f32; 3],
    /// How far around that place they stand.
    pub radius: f32,
    /// How many there are, relative to a cubic parsec around the sun.
    pub stars: f32,
}
impl Anatomy {
    /// With a map that has `edge` texels along each edge. O(texels * arms + parts of all groups).
    pub fn new(build: Build, edge: usize) -> Self {
        let map = coarser(map(&build, edge), |texels| {
            std::array::from_fn(|part| {
                half(0.25 * texels.iter().map(|texel| whole(texel[part])).sum::<f32>())
            })
        });
        Self {
            map,
            swarms: swarms(&build),
            build,
        }
    }
    fn edge(&self) -> usize {
        1 << (self.map.len() - 1)
    }
    /// The map of a population at a place in the disc, between the four closest texels of a level. O(1).
    fn stars_from_above(&self, level: usize, population: Population, place: [f64; 2]) -> f64 {
        let texels = self.edge() >> level;
        // There is no disc.
        if texels < 2 {
            return 0.0;
        }
        let reach = self.build.reach();
        let [x, y] = on_map(place, reach).map(|way| {
            let texel = (0.5 + 0.5 * way / reach) * texels as f64 - 0.5;
            // Not `clamp`, whose check of a limit that varies writes both as text.
            texel.max(0.0).min(texels as f64 - 1.001)
        });
        let [column, row] = [x, y].map(|axis| axis as usize);
        let [right, down] = [x.fract(), y.fract()];
        let value = |x: usize, y: usize| {
            let texel = self.map[level][(row + y) * texels + column + x];
            f64::from(whole(texel[population as usize]))
        };
        let above = value(0, 0) + (value(1, 0) - value(0, 0)) * right;
        let below = value(0, 1) + (value(1, 1) - value(0, 1)) * right;
        above + (below - above) * down
    }

    /// Where the map has the stars of a population that are at some place. O(1).
    fn on_map(&self, population: Population, place: Vector) -> Vector {
        match population {
            // They are spread so evenly that swirls make no difference.
            Population::Old => place,
            Population::Young => SWIRLS.moved(place, self.build.disc.thickness),
        }
    }
    /// How many stars of a population there are in the same space as one around the sun. O(1).
    pub fn density(&self, population: Population, place: Vector) -> f64 {
        let round = match population {
            Population::Old => self.build.round(place),
            Population::Young => 0.0,
        };
        let [x, y, z] = self.on_map(population, place);
        let column = self.stars_from_above(0, population, [x, y]);
        let Middle { height, thickness } = self.middle([x, y]);
        round + column * layer(population, (z - height).abs() / thickness) / thickness
    }
    /// The mean of what the disc has within some parsecs around a place, but at the same height. O(1).
    pub fn mean_disc(&self, population: Population, place: Vector, within: f64) -> f64 {
        let [x, y, z] = self.on_map(population, place);
        let texel = 2.0 * self.build.reach() / self.edge() as f64;
        let coarsest = self.map.len().min(5) - 1;
        let level = (within / texel).max(1.0).log2().min(coarsest as f64) as usize;
        let Middle { height, thickness } = self.middle([x, y]);
        let column = self.stars_from_above(level, population, [x, y]);
        column * layer(population, (z - height).abs() / thickness) / thickness
    }
    /// The plane in the middle of the disc. O(1).
    pub fn middle(&self, [x, y]: [f64; 2]) -> Middle {
        let radius = x.hypot(y);
        Middle {
            height: self.build.warp.height(radius, (-y).atan2(x)),
            thickness: self.build.thickness(radius),
        }
    }
}
/// Where the middle of the disc is above its plane, and how thick it is there, relative to around the
/// sun.
#[derive(Clone, Copy, Debug)]
pub struct Middle {
    pub height: f64,
    pub thickness: f64,
}
/// How many stars there are at a distance from the middle of the disc, relative to that middle. O(1).
fn layer(population: Population, away: f64) -> f64 {
    match population {
        Population::Old => (DISCS.iter())
            .map(|[share, height]| share * (-away / height).exp())
            .sum(),
        Population::Young => (-away / YOUNG_HEIGHT).exp(),
    }
}

/// The finest map. O(texels * arms + parts of all groups).
fn map(build: &Build, edge: usize) -> Vec<Texel> {
    /// Old stars have no details smaller than that share of the map.
    const OLD_EDGE: usize = 256;
    /// What does not depend on the turn is worked out for so many rings, which are as wide as each
    /// other on the map, and changes evenly between them.
    const RINGS: usize = 512;
    if !build.has_disc() {
        return vec![Texel::default()];
    }
    let reach = build.reach();
    let arms = Arms::new(build);
    let rare = if edge < MAP_EDGE { 4 } else { 1 };
    let clouds = Clouds::new(&Groups::new(build, &arms, edge, reach, rare));
    let old = Layer::new(OLD_EDGE.min(edge), reach, |[x, y]| {
        arms.old_stars(x.hypot(y), (-y).atan2(x)) as f32
    });
    let ring = |index: usize| {
        let share = (index as f64 / RINGS as f64).clamp(1e-4, 1.0);
        let [radius, _] = from_map([reach * share, 0.0], reach);
        let Ring { old, core, dust } = Ring::new(build, radius);
        let gathered = build.in_arms(radius);
        let even = build.atomic.at(radius) * (1.0 - gathered * DISSOLVED)
            + build.molecular.at(radius) * (1.0 - gathered);
        // Those that are too old to be near where they were born are spread evenly.
        let young = core + (1.0 - f64::from(GATHERED)) * build.births.at(radius) / SUN_BIRTHS;
        [old, young, core, even, dust].map(|part| part as f32)
    };
    // Those for the corners, which are beyond every ring, are as the last one.
    let rings: Vec<_> = (0..2 * RINGS).map(ring).collect();
    let texel = |index: usize| {
        let place = texel_middle(index, edge, reach);
        let way = place[0].hypot(place[1]) / reach * RINGS as f64;
        let [before, after] = [0, 1].map(|next| &rings[way as usize + next]);
        let [stars, young, core, even, dust] = std::array::from_fn(|part| {
            before[part] + (after[part] - before[part]) * way.fract() as f32
        });
        let hydrogen = core + clouds.hydrogen.at(place);
        let gas = even
            + clouds.molecular.at(place)
            + clouds.atomic.at(place)
            + GAS_AROUND as f32 * hydrogen;
        [
            stars * old.at(place),
            young + GATHERED * (clouds.young.at(place) + clouds.faded.at(place)),
            dust * gas,
            hydrogen * caught(gas),
        ]
        .map(half)
    };
    (0..edge * edge).map(texel).collect()
}
/// How much of what hot stars give off to make hydrogen shine finds any, with so many solar masses of gas
/// above a square parsec: without gas, nothing shines. O(1).
fn caught(gas: f32) -> f32 {
    /// As much as ten atoms in each cubic centimetre along 40 parsecs, which is what shining clouds are
    /// like.
    const ENOUGH: f32 = 10.0;
    1.0 - (-gas / ENOUGH).exp()
}
/// What a galaxy with a disc has at some distance from its middle.
struct Ring {
    /// Old stars, as in a [`Texel`].
    old: f64,
    /// Young stars in the very middle, relative to around the sun.
    core: f64,
    /// As in a [`Texel`], for each solar mass of gas above a square parsec.
    dust: f64,
}
impl Ring {
    /// O(1).
    fn new(build: &Build, radius: f64) -> Self {
        let [strength, size] = build.births.core;
        // Gas further in has more of the elements that dust is made of, by 0,05 powers of ten for each
        // kiloparsec in our galaxy, but not within the bar.
        let lengths = (radius / build.disc.length).max(1.54);
        Self {
            old: build.disc.at(radius),
            core: strength * (-(radius / size).powi(2)).exp(),
            dust: build.metals * 10f64.powf(-0.13 * (lengths - 3.15)) / SUN_GAS,
        }
    }
}
/// The mean of all texels of a map around the middle, at even steps on the map from there to its edge.
/// O(1).
pub fn profile(build: &Build) -> [Texel; PROFILE] {
    if !build.has_disc() {
        return [Texel::default(); PROFILE];
    }
    let reach = build.reach();
    std::array::from_fn(|step| {
        // At the edge itself, there is nothing, which is infinitely far away.
        let share = (step as f64 / (PROFILE - 1) as f64).clamp(1e-3, 0.999);
        let [radius, _] = from_map([reach * share, 0.0], reach);
        let Ring { old, core, dust } = Ring::new(build, radius);
        let young = core + build.births.at(radius) / SUN_BIRTHS;
        let gas = build.atomic.at(radius) + build.molecular.at(radius);
        // Most hot stars still have gas around them.
        let shining = 0.45 * young;
        [old, young, dust * gas, shining].map(|part| half(part as f32))
    })
}
/// O(swarms).
fn swarms(build: &Build) -> Vec<Swarm> {
    /// Of the shells that they stand on, relative to the size of the bulge and to that of the halo.
    const NEAREST: f64 = 0.002;
    const FURTHEST: f64 = 30.0;
    const SHELLS: usize = 32;
    const SWARMS: usize = 32;
    let round = if build.bulge.density > 0.0 {
        build.bulge.size[0]
    } else {
        build.halo.size
    };
    let [nearest, furthest] = [NEAREST * round, FURTHEST * build.halo.size];
    let step = (furthest / nearest).ln() / (SHELLS - 1) as f64;
    let swarm = |index: usize| {
        let distance = nearest * ((index / SWARMS) as f64 * step).exp();
        let height = 2.0 * ((index % SWARMS) as f64 + 0.5) / SWARMS as f64 - 1.0;
        // Turning by the golden angle spreads them evenly.
        let (sine, cosine) = (2.399_963 * index as f64).sin_cos();
        let side = (1.0 - height * height).sqrt();
        let place = [side * cosine, side * sine, height].map(|axis| axis * distance);
        let space = 4.0 * PI * distance.powi(3) * step / SWARMS as f64;
        Swarm {
            place: place.map(|axis| axis as f32),
            // That of a ball with as much space.
            radius: (0.75 / PI * space).cbrt() as f32,
            stars: (space * build.round(place)) as f32,
        }
    };
    (0..SHELLS * SWARMS).map(swarm).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{glsl, population::Host};

    #[test]
    fn the_formulas_match_the_shaders() {
        glsl::assert_constants(&[
            ("thick_height", DISCS[1][1]),
            ("profile_steps", PROFILE as f64),
        ]);
        let shares = DISCS.map(|[share, _]| share);
        assert_eq!(glsl::constant_vector("old_shares"), shares);
        let heights = glsl::constant_vector("thin_heights");
        assert_eq!(heights[..2], Population::ALL.map(Population::height));
    }

    #[test]
    fn numbers_of_16_bits_are_almost_as_they_were() {
        for value in [1.0f32, 0.3, 1e-3, 77.7, 6e4, -0.3, -8.8] {
            assert!((whole(half(value)) / value - 1.0).abs() < 5e-4, "{value}");
        }
        assert_eq!([0.0, 1.0, 1e9, -2.0].map(half), [0, 0x3c00, 0x7bff, 0xc000]);
    }

    #[test]
    fn a_map_has_as_much_as_the_profile_that_it_replaces() {
        let anatomy = &Host::some().anatomy;
        let edge = anatomy.edge();
        let mut rings = [[0.0; 4]; PROFILE];
        let mut counts = [0.0; PROFILE];
        for (index, texel) in anatomy.map[0].iter().enumerate() {
            let [x, y] = texel_middle(index, edge, 1.0);
            let step = (x.hypot(y) * (PROFILE - 1) as f64).round() as usize;
            if step < PROFILE {
                counts[step] += 1.0;
                for (sum, part) in rings[step].iter_mut().zip(texel) {
                    *sum += f64::from(whole(*part));
                }
            }
        }
        let profile = profile(&anatomy.build);
        // The middle is brighter than the ring around it, and there is next to nothing far outside.
        for step in 2..PROFILE - 4 {
            for part in 0..4 {
                let mean = rings[step][part] / counts[step];
                let share = mean / f64::from(whole(profile[step][part])).max(1e-3);
                // Old stars are spread evenly, and the others stand in groups.
                let most = [1.2, 2.5, 2.5, 3.5][part];
                assert!(
                    (1.0 / most..most).contains(&share),
                    "{step} {part}: {share}"
                );
            }
        }
    }

    #[test]
    fn hydrogen_shines_only_where_there_are_young_stars_and_gas() {
        assert_eq!(caught(0.0), 0.0);
        let anatomy = &Host::some().anatomy;
        for texel in &anatomy.map[0] {
            let [_, young, dust, hydrogen] = texel.map(whole);
            if hydrogen > 0.5 {
                assert!(young > 0.0 && dust > 0.0, "{texel:?}");
            }
        }
    }
}
