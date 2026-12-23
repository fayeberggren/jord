//! Which stars exist.
//!
//! Like terrain, they follow from the seed, wherever anyone looks. Stars of similar brightness form
//! a class. Each class has its own cubic lattice of cells, and the stars of a cell follow from the
//! cell alone. Brighter classes have fewer stars and wider cells, so that looking up all stars that
//! can be seen from a place takes about as long for one class as for any other.

use crate::{
    universe::Location,
    vector::{Vector, dot, length, sum, unit},
};

/// In metres.
pub const PARSEC: f64 = 3.085_677_581_491_367e16;
pub const CLASSES: usize = 14;
/// The absolute magnitude of a star with the sun's power.
pub const SUN_MAGNITUDE: f64 = 4.83;
/// The faintest stars that can be seen, in magnitudes.
pub const FAINTEST: f64 = 7.5;
/// A place in a class's cell takes that many bits along each axis.
const PLACE_BITS: u32 = 29;
/// Binary logarithm of steps along a cell of the brightest class. The cells of each further class
/// are half as wide.
const WIDEST_CELL: u32 = 99;
/// Cells with more stars than that are divided.
const MOST_STARS: f64 = 32.0;

/// Stars in 10.000 cubic parsecs around the sun, for absolute magnitudes from -6 on, each up to
/// half a magnitude brighter or fainter. From LeDrew, "The Real Starry Sky", 2001, table 1.
const LUMINOSITIES: [f64; 21] = [
    1e-4, 6e-4, 0.0029, 0.013, 0.05, 0.25, 1.0, 3.0, 5.0, 12.0, 17.0, 29.0, 30.0, 32.0, 33.0, 42.0,
    70.0, 90.0, 127.0, 102.0, 102.0,
];
/// The brightest absolute magnitude there.
const BRIGHTEST: f64 = -6.5;

/// How many times brighter one magnitude is than another.
pub fn brighter(magnitude: f64, than: f64) -> f64 {
    10f64.powf(0.4 * (than - magnitude))
}
/// From how many parsecs a star of an absolute magnitude has some other magnitude.
fn visibility(absolute: f64, apparent: f64) -> f64 {
    10f64.powf(0.2 * (apparent - absolute) + 1.0)
}

/// Numbers that look random, all of which follow from the first ones.
pub struct Random(u64);
impl Random {
    /// O(sources).
    pub fn new(sources: &[u64]) -> Self {
        let mut random = Self(0);
        for source in sources {
            random.0 = random.next() ^ source;
        }
        random
    }
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ mixed >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ mixed >> 31
    }
    /// A whole number of that many bits.
    pub fn bits(&mut self, count: u32) -> u64 {
        self.next() >> (64 - count)
    }
    /// From 0 up to but without 1.
    pub fn share(&mut self) -> f64 {
        self.bits(53) as f64 / (1u64 << 53) as f64
    }
    /// How often something happens that happens `mean` times on average. O(mean).
    fn count(&mut self, mean: f64) -> u32 {
        let (least, mut product, mut count) = ((-mean).exp(), self.share(), 0);
        while product > least {
            product *= self.share();
            count += 1;
        }
        count
    }
}

/// Stars of similar brightness.
#[derive(Clone, Copy, Debug)]
pub struct Class {
    index: usize,
    /// Absolute, from the brightest star to the faintest.
    magnitudes: [f64; 2],
    /// In a cubic parsec around the sun.
    density: f64,
}
impl Class {
    /// Each is as much brighter than the next as doubles the distance from which it can be seen.
    pub fn all() -> [Self; CLASSES] {
        std::array::from_fn(|index| {
            // The brightest stars can be seen from two cells away.
            let brightest = |index: usize| {
                let distance = 2.0 * edge(WIDEST_CELL - index as u32);
                (FAINTEST + 5.0 - 5.0 * distance.log10()).max(BRIGHTEST)
            };
            let magnitudes = [index, index + 1].map(brightest);
            Self {
                index,
                magnitudes,
                density: stars_between(magnitudes),
            }
        })
    }
    /// Binary logarithm of steps along a cell.
    fn shift(&self) -> u32 {
        WIDEST_CELL - self.index as u32
    }
    /// Binary logarithm of the steps of which the way between any two stars has a whole number.
    pub fn unit(&self) -> u32 {
        self.shift() - PLACE_BITS
    }
    /// From how many parsecs its brightest star has a magnitude.
    pub fn visibility(&self, apparent: f64) -> f64 {
        visibility(self.magnitudes[0], apparent)
    }
    /// Whether stars of an absolute magnitude belong to it.
    pub fn has(&self, magnitude: f64) -> bool {
        (self.magnitudes[0]..self.magnitudes[1]).contains(&magnitude)
    }
    /// The absolute magnitude of one of its stars. O(entries of [`LUMINOSITIES`]).
    fn magnitude(&self, random: &mut Random) -> f64 {
        let mut left = random.share() * self.density;
        for [brightest, faintest, stars] in bins(self.magnitudes) {
            if left < stars {
                return brightest + (faintest - brightest) * left / stars;
            }
            left -= stars;
        }
        self.magnitudes[1]
    }
}
/// The width of a cell in parsecs, from the binary logarithm of its steps.
fn edge(shift: u32) -> f64 {
    2f64.powi(shift as i32 - 32) / PARSEC
}
/// The parts of a range of magnitudes that lie in different entries of [`LUMINOSITIES`]: from
/// where to where, and stars in a cubic parsec. O(entries).
fn bins([first, last]: [f64; 2]) -> impl Iterator<Item = [f64; 3]> {
    (0..).zip(LUMINOSITIES).filter_map(move |(index, stars)| {
        let brightest = BRIGHTEST + f64::from(index);
        let (from, to) = (first.max(brightest), last.min(brightest + 1.0));
        (from < to).then_some([from, to, stars * 1e-4 * (to - from)])
    })
}
fn stars_between(magnitudes: [f64; 2]) -> f64 {
    bins(magnitudes).map(|[_, _, stars]| stars).sum()
}

/// A flat disc of stars with a bulge in its middle.
#[derive(Clone, Copy, Debug)]
pub struct Galaxy {
    pub seed: u64,
    pub middle: Location,
    /// At right angles to the disc, with length one.
    pub normal: Vector,
}
/// How far the home star is from the middle, in parsecs.
const HOME_RADIUS: f64 = 8200.0;
/// Within how many parsecs the home star is alone.
const HOME_SPACE: f64 = 0.3;
impl Galaxy {
    /// The one with the first planet, whose star stands in the disc.
    pub fn home() -> Self {
        // From where the game starts, its middle is ahead, a little to the left and above the
        // hills, and the disc rises to the right.
        let middle = [0.401729, 0.901387, -0.161604];
        Self {
            seed: 1,
            middle: Location::default().beside(middle.map(|axis| axis * HOME_RADIUS * PARSEC)),
            normal: unit([0.471867, -0.052513, 0.880104]),
        }
    }

    /// Stars in the same space as one around the sun, by the distance from the galaxy's axis and
    /// that from the disc, in parsecs. It never grows with either of them.
    fn density([radius, height]: [f64; 2]) -> f64 {
        /// The disc has e times fewer stars this much further out, or above it. For the length, see
        /// Juric and others, "The Milky Way Tomography with SDSS", 2008. The height is that of all
        /// light, from Flynn and others, "On the mass-to-light ratio of the local Galactic disc",
        /// 2006.
        const LENGTH: f64 = 2600.0;
        const HEIGHT: f64 = 230.0;
        /// The bulge, by the shape in McMillan, "The mass distribution and gravitational potential
        /// of the Milky Way", 2017, and about as bright as ours.
        const BULGE: f64 = 1240.0;
        const CORE: f64 = 75.0;
        const END: f64 = 2100.0;
        const FLATNESS: f64 = 0.5;
        let disc = ((HOME_RADIUS - radius) / LENGTH - height / HEIGHT).exp();
        let distance = radius.hypot(height / FLATNESS);
        let share = distance / END;
        disc + BULGE * (-share * share).exp() / (1.0 + distance / CORE).powf(1.8)
    }
    /// A place in parsecs from the middle, as [`Self::density`] takes it.
    fn around(&self, place: Vector) -> [f64; 2] {
        let height = dot(place, self.normal);
        let square = dot(place, place) - height * height;
        [square.max(0.0).sqrt(), height.abs()]
    }
    /// In parsecs from the middle.
    fn place(&self, location: Location) -> Vector {
        location.from(self.middle).map(|axis| axis / PARSEC)
    }

    /// How far a fast way may lead at once in any direction, in metres: further the further the
    /// stars of the disc are away. O(1).
    pub fn reach(&self, location: Location) -> f64 {
        /// Parsecs from the middle to where the disc ends.
        const END: f64 = 15_000.0;
        /// From within the disc.
        const LEAST: f64 = 300.0;
        let [radius, height] = self.around(self.place(location));
        ((radius - END).max(0.0).hypot(height) + LEAST) * PARSEC
    }

    /// Calls `found` with the place and the absolute magnitude of every star of a class within
    /// `reach` parsecs, and of some further away. O(stars), as long as cells around there have
    /// some.
    pub fn stars(
        &self,
        class: &Class,
        location: Location,
        reach: f64,
        found: &mut impl FnMut(Location, f64),
    ) {
        let search = Search {
            galaxy: self,
            class,
            place: self.place(location),
            reach,
        };
        let shift = class.shift();
        let cells = (reach / edge(shift)) as i64 + 1;
        let middle = location.cell(shift);
        for x in -cells..=cells {
            for y in -cells..=cells {
                for z in -cells..=cells {
                    let cell = [middle[0] + x, middle[1] + y, middle[2] + z];
                    search.visit(shift, cell, found);
                }
            }
        }
    }

    /// The magnitude of the faintest stars to be shown somewhere: [`FAINTEST`], or less where that
    /// would be too many. O(1).
    pub fn faintest(&self, classes: &[Class; CLASSES], location: Location) -> f64 {
        /// Stars that can be seen at once.
        const MOST: f64 = 40_000.0;
        /// Balls around the place, each twice as wide as the one before, and directions in which to
        /// look at the density in each.
        const BALLS: usize = 18;
        const DIRECTIONS: usize = 32;
        const SMALLEST: f64 = 0.0625;
        let place = self.place(location);
        // Stars in each ball, relative to one cubic parsec around the sun.
        let mut inside = [0.0; BALLS];
        let mut total = 0.0;
        for (ball, inside) in inside.iter_mut().enumerate() {
            let radius = SMALLEST * f64::from(1u32 << ball);
            let within = if ball == 0 { 0.0 } else { 0.5 * radius };
            // Half of the space between the two lies within that.
            let middle = (0.5 * (radius.powi(3) + within.powi(3))).cbrt();
            let mean: f64 = (0..DIRECTIONS)
                .map(|index| {
                    let height = 1.0 - (2.0 * index as f64 + 1.0) / DIRECTIONS as f64;
                    let (sine, cosine) = (index as f64 * 2.399_963_229_728_653).sin_cos();
                    let side = (1.0 - height * height).sqrt() * middle;
                    let way = [side * cosine, height * middle, side * sine];
                    Self::density(self.around(sum([(1.0, place), (1.0, way)])))
                })
                .sum::<f64>()
                / DIRECTIONS as f64;
            total += mean * 4.0 / 3.0 * std::f64::consts::PI * (radius.powi(3) - within.powi(3));
            *inside = total;
        }
        let within = |distance: f64| {
            let ball = (distance / SMALLEST)
                .log2()
                .clamp(0.0, BALLS as f64 - 1.001);
            let share = ball.fract();
            let [less, more] = [0, 1].map(|next| inside[ball as usize + next].max(1e-300).ln());
            (less + (more - less) * share).exp()
        };
        let visible = |faintest: f64| -> f64 {
            let stars = |[first, last, stars]: [f64; 3]| {
                stars * within(visibility(0.5 * (first + last), faintest))
            };
            let all = |class: &Class| bins(class.magnitudes).map(stars).sum::<f64>();
            classes.iter().map(all).sum()
        };
        if visible(FAINTEST) <= MOST {
            return FAINTEST;
        }
        let (mut brighter, mut fainter) = (FAINTEST - 16.0, FAINTEST);
        for _ in 0..16 {
            let middle = 0.5 * (brighter + fainter);
            if visible(middle) <= MOST {
                brighter = middle;
            } else {
                fainter = middle;
            }
        }
        brighter
    }
}

/// For the stars of a class around some place.
struct Search<'a> {
    galaxy: &'a Galaxy,
    class: &'a Class,
    /// In parsecs from the galaxy's middle.
    place: Vector,
    reach: f64,
}
impl Search<'_> {
    /// Goes through a cell with an edge of 2^`shift` steps. O(stars).
    fn visit(&self, shift: u32, cell: [i64; 3], found: &mut impl FnMut(Location, f64)) {
        let corner = Location::of_cell(shift, cell);
        let edge = edge(shift);
        let middle = self.galaxy.place(corner).map(|axis| axis + 0.5 * edge);
        // Of a ball around the cell.
        let radius = 0.5 * 3f64.sqrt() * edge;
        if length(sum([(1.0, middle), (-1.0, self.place)])) > self.reach + radius {
            return;
        }
        // There is no place in the cell with a higher density.
        let closest = self
            .galaxy
            .around(middle)
            .map(|axis| (axis - radius).max(0.0));
        let most = Galaxy::density(closest);
        let mean = most * self.class.density * edge.powi(3);
        // One star in a thousand million of such cells makes no difference.
        if mean < 1e-9 {
            return;
        }
        let unit = self.class.unit();
        if mean > MOST_STARS && shift > unit + 9 {
            for half in 0..8 {
                let cell = std::array::from_fn(|axis| 2 * cell[axis] + (half >> axis & 1));
                self.visit(shift - 1, cell, found);
            }
            return;
        }
        let [x, y, z] = cell.map(|axis| axis as u64);
        let kind = u64::from(shift) << 8 | self.class.index as u64;
        let mut random = Random::new(&[self.galaxy.seed, kind, x, y, z]);
        for _ in 0..random.count(mean) {
            let place = [(); 3].map(|()| random.bits(shift - unit));
            let location = corner.further(unit, place.map(|axis| axis as i64));
            let is_kept = random.share() * most
                < Galaxy::density(self.galaxy.around(self.galaxy.place(location)));
            let magnitude = self.class.magnitude(&mut random);
            let from_home = length(location.from(Location::default()));
            if is_kept && from_home > HOME_SPACE * PARSEC {
                found(location, magnitude);
            }
        }
    }
}
