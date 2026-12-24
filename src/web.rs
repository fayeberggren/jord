//! Which galaxies exist.
//!
//! Like stars, they follow from the cell of a lattice that they are in, wherever anyone looks. They
//! do not stay where the lattice has them, but flow together as real ones have since the beginning:
//! out of places that were a little emptier than others, and into walls, streams, and knots between
//! these. How far each has come is a sum of waves, by Zel'dovich, "Gravitational instability: An
//! approximate theory for large density perturbations", 1970. Around each of these galaxies, others
//! gather that are smaller: the heavier it is, the more.
//!
//! Lengths are in megaparsecs, and masses in those of the sun.

use crate::{
    anatomy::YOUNG_HEIGHT,
    cosmos::{Past, horizon, past},
    galaxy::{Build, COLUMN, Kind, SUN_HEIGHT, Traits},
    groups::SUN_BIRTHS,
    population::{PARSEC, visibility},
    random::Random,
    stellar::{Population, brightness, light_around_sun, reddened},
    universe::Location,
    vector::{Vector, cross, length, sum, unit},
    vectorised::vectorised,
};
use std::{array, f64::consts::PI, sync::LazyLock};

/// In metres.
pub const MEGAPARSEC: f64 = 1e6 * PARSEC;
/// How wide the universe is. It has no edge: whoever goes that far along any axis is back where they
/// began, as with [`Location`]. In truth nobody knows, but it is at least a few hundred times as large
/// as what can be seen of it: Vardanyan, Trotta, and Silk, "Applications of Bayesian model averaging to
/// the curvature and size of the Universe", 2011.
fn width() -> f64 {
    2f64.powi(128 - 32) / MEGAPARSEC
}

/// A galaxy, from which everything else about it follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Galaxy {
    pub seed: u64,
    pub middle: Location,
    pub kind: Kind,
    /// The mass of its stars.
    pub stars: f64,
}
impl Galaxy {
    /// Of length one and at right angles: two in the disc, and one out of it. O(1).
    pub fn axes(&self) -> [Vector; 3] {
        let mut random = Random::new(&[self.seed, 8]);
        let normal = random.direction();
        let beside = loop {
            let way = cross(normal, random.direction());
            if length(way) > 0.1 {
                break unit(way);
            }
        };
        [beside, cross(normal, beside), normal]
    }
    /// O(1).
    pub fn build(&self) -> Build {
        Build::new(self.kind, self.stars, self.seed)
    }
    /// Within how many parsecs from its middle half of its light is. O(1).
    pub fn half(&self) -> f64 {
        Traits::new(self.kind, self.stars, self.seed).half
    }
    /// Its red, green, and blue light at a place some megaparsecs away, relative to a star of magnitude
    /// zero. It has been on its way for so long that it shows how the galaxy was then. None has come from
    /// beyond the horizon. O(1).
    pub fn light(&self, distance: f64) -> Option<[f64; 3]> {
        /// How much the dust leaves of it on average.
        const LEFT: f64 = 0.8;
        /// The temperatures of old and young stars that give most of their light.
        const HOT: [f64; 2] = [4800.0, 11_000.0];
        let Past { ago, stretch } = past(distance)?;
        let traits = Traits::new(self.kind, self.stars, self.seed);
        let left = if traits.births > 0.0 { LEFT } else { 1.0 };
        let amounts = [
            self.stars / COLUMN * SUN_HEIGHT * grown(ago),
            traits.births / SUN_BIRTHS * 2.0 * YOUNG_HEIGHT * busier(stretch),
        ];
        // Longer waves are as if from cooler stars, and as if they were closer by.
        let light = PALETTE.light(traits.warmth / stretch);
        let away = (distance * MEGAPARSEC / PARSEC / stretch).max(100.0);
        let near = [0, 1].map(|population| {
            left * amounts[population] * reddened(HOT[population], stretch) / (away * away)
        });
        Some(array::from_fn(|part| {
            light[0][part] * near[0] + light[1][part] * near[1]
        }))
    }
}
/// The share of all stars that were there so many billion years ago, and how many times as many as now
/// became stars when the universe was so many times smaller. After Madau and Dickinson, "Cosmic
/// Star-Formation History", 2014: half of all stars are older than eight and a half billion years, and
/// a quarter older than ten and a half. O(1).
fn grown(ago: f64) -> f64 {
    let age = (1.0 - ago / 13.8).max(1e-3);
    1.0 / (1.0 + (1.0 - age) * (0.42 / age).powf(2.2))
}
fn busier(stretch: f64) -> f64 {
    stretch.powf(2.7) / (1.0 + (stretch / 2.9).powf(5.6))
}
/// The absolute magnitude that no galaxy with so many solar masses of stars is brighter than. O(1).
fn brightest(stars: f64) -> f64 {
    let [old, young] = PALETTE.light(1.0).map(brightness);
    let light = old * stars / COLUMN * SUN_HEIGHT
        + young * Traits::most_births(stars) / SUN_BIRTHS * 2.0 * YOUNG_HEIGHT;
    -2.5 * (0.01 * light).log10()
}

/// The light of both populations around the sun, for stars that are hotter or cooler than there.
pub struct Palette([[[f64; 3]; 2]; Self::STEPS]);
pub static PALETTE: LazyLock<Palette> = LazyLock::new(|| {
    Palette(array::from_fn(|step| {
        let warmth = Palette::ENDS[0] + step as f64 * Palette::WIDTH;
        Population::ALL.map(|population| light_around_sun(population, warmth))
    }))
});
impl Palette {
    const STEPS: usize = 17;
    const ENDS: [f64; 2] = [0.4, 1.2];
    const WIDTH: f64 = (Self::ENDS[1] - Self::ENDS[0]) / (Self::STEPS - 1) as f64;
    /// O(1).
    pub fn light(&self, warmth: f64) -> [[f64; 3]; 2] {
        let place = (warmth - Self::ENDS[0]) / Self::WIDTH;
        let place = place.clamp(0.0, Self::STEPS as f64 - 1.001);
        let [cooler, hotter] = [0, 1].map(|next| &self.0[place as usize + next]);
        array::from_fn(|population| {
            array::from_fn(|part| {
                let [from, to] = [cooler, hotter].map(|light| light[population][part]);
                from + (to - from) * place.fract()
            })
        })
    }
}

/// How many galaxies there are, by table 1 of Moffett and others (see [`Kind`]): the power of ten of the
/// mass above which there are next to none, how many more there are below it, and how many in a cubic
/// megaparsec. They have counted those that look like a ball, those with large bulges, and those with
/// small ones, and then irregular and compact ones.
const COUNTED: [[f64; 3]; 5] = [
    [11.02, -0.888, 0.865e-3],
    [10.44, 0.127, 2.90e-3],
    [10.39, -0.734, 2.43e-3],
    [9.755, -1.69, 1.14e-3],
    [9.30, -1.71, 0.738e-3],
];
/// How many there are of each kind in a cubic megaparsec, for each power of ten of the mass, if they do
/// not belong to a larger one.
///
/// From so far away, most discs without arms look like balls. Of all galaxies closer by with more than
/// six billion solar masses, 8 % are elliptical ones, 22 % are lenticular ones, and 70 % others, by table
/// 2 of Cappellari and others, "The ATLAS3D project - I", 2011. With those of [`companion_kind`], there
/// are as many here. O(1).
fn alone(log: f64) -> [(Kind, f64); 5] {
    let [balls, early, late, irregular, compact] = COUNTED.map(|numbers| number(numbers, log));
    // Small ones without gas have nearly all lost it to a larger one, by Geha and others, "A Stellar Mass
    // Threshold for Quenching of Field Galaxies", 2012.
    let balls = balls * (log - 9.5).clamp(0.0, 1.0);
    let round = round_share(log);
    [
        (Kind::Elliptical, balls * round),
        (Kind::Lenticular, balls * (1.0 - round)),
        (Kind::Spiral, early + late),
        (Kind::Irregular, irregular),
        (Kind::Compact, compact),
    ]
    .map(|(kind, count)| (kind, ALONE * count))
}
/// How many of the galaxies without gas have no disc: the heaviest ones, which have come from others that
/// fell together, and small ones. O(1).
fn round_share(log: f64) -> f64 {
    const LEAST: f64 = 0.2;
    let more = (log - 10.6).max(9.8 - log) / 0.8;
    LEAST + (1.0 - LEAST) * more.clamp(0.0, 1.0)
}
/// Those of one entry in a cubic megaparsec, for each power of ten of the mass. O(1).
fn number([knee, slope, count]: [f64; 3], log: f64) -> f64 {
    let above = log - knee;
    std::f64::consts::LN_10 * count * 10f64.powf(above * (slope + 1.0)) * (-10f64.powf(above)).exp()
}
/// How many of them do not belong to a larger one.
const ALONE: f64 = 0.63;
/// The masses of the heaviest galaxies and the lightest ones, as powers of ten. With these, there are
/// about two trillion within any horizon, as many as Conselice and others have estimated: "The Evolution
/// of Galaxy Number Density at z < 8 and its Implications", 2016.
const HEAVIEST: f64 = 12.1;
const LIGHTEST: f64 = 7.1;
/// Galaxies of similar mass form a class, the heaviest ones the first one.
pub const CLASSES: usize = 10;

/// The stars of the galaxy in the middle of all matter of some mass that has fallen together, by
/// Moster, Naab, and White, "Galactic star formation and accretion histories from matching galaxies to
/// dark matter haloes", 2012, table 1. O(1).
fn stars_within(matter: f64) -> f64 {
    let relative = matter / 10f64.powf(11.59);
    2.0 * 0.0351 * matter / (relative.powf(-1.376) + relative.powf(0.608))
}
/// The other way around. O(1).
fn matter_around(stars: f64) -> f64 {
    let (mut less, mut more) = (9.0, 15.3);
    for _ in 0..24 {
        let middle = 0.5 * (less + more);
        if stars_within(10f64.powf(middle)) < stars {
            less = middle;
        } else {
            more = middle;
        }
    }
    10f64.powf(less)
}

/// Galaxies of similar mass that do not belong to a larger one.
#[derive(Debug)]
struct Class {
    index: u64,
    /// As a power of ten, from the heaviest to the lightest.
    logs: [f64; 2],
    /// How many there are in a cubic megaparsec.
    count: f64,
    /// Binary logarithm of steps along a cell.
    shift: u32,
    /// Those of each kind and of masses between [`Class::PARTS`] steps.
    kinds: Vec<(Kind, f64, f64)>,
    /// The absolute magnitude that none of them is brighter than.
    brightest: f64,
    /// By how many powers of e more of them there are where there was twice as much matter as usual in
    /// the beginning, and that for the usual place.
    gathering: [f64; 2],
}
/// Binary logarithm of the steps of a [`Location`] in a megaparsec.
fn shift_of(megaparsecs: f64) -> f64 {
    (megaparsecs * MEGAPARSEC).log2() + 32.0
}
impl Class {
    const PARTS: usize = 5;
    /// O(1).
    fn new(index: usize, unevenness: f64) -> Self {
        let width = (HEAVIEST - LIGHTEST) / CLASSES as f64;
        let heaviest = HEAVIEST - width * index as f64;
        let part = width / Self::PARTS as f64;
        let kinds: Vec<_> = (0..Self::PARTS)
            .flat_map(|step| {
                let log = heaviest - part * (step as f64 + 0.5);
                alone(log).map(|(kind, count)| (kind, log, part * count))
            })
            .collect();
        let count = kinds.iter().map(|(_, _, count)| count).sum::<f64>();
        let gathering = 0.6 + 0.35 * (heaviest - 9.0).max(0.0);
        // One or two in each cell.
        let shift = shift_of((1.5 / count).cbrt()).round() as u32;
        Self {
            index: index as u64,
            logs: [heaviest, heaviest - width],
            count,
            shift,
            kinds,
            brightest: brightest(10f64.powf(heaviest)),
            // With the second one, there are as many on average as without the first one.
            gathering: [gathering, -0.5 * gathering * gathering * unevenness],
        }
    }
    /// The kind of one of them, and the power of ten of its mass. O(1).
    fn any(&self, random: &mut Random) -> (Kind, f64) {
        let mut lot = random.share() * self.count;
        let width = (self.logs[0] - self.logs[1]) / Self::PARTS as f64;
        let (kind, log, _) = (self.kinds.iter())
            .find(|(_, _, count)| {
                lot -= count;
                lot < 0.0
            })
            .unwrap_or(&self.kinds[0]);
        (*kind, log + width * (random.share() - 0.5))
    }
}

/// How galaxies have come to flow together.
pub struct Universe {
    waves: Waves,
    classes: [Class; CLASSES],
}
/// Waves in the matter of the young universe: how many turns of each a megaparsec along each axis is,
/// with which turn it begins, how far it carries galaxies along each axis, and how much more matter it
/// gathers.
struct Waves {
    turns: [[f64; Self::COUNT]; 3],
    begin: [f64; Self::COUNT],
    carried: [[f64; Self::COUNT]; 3],
    gathered: [f64; Self::COUNT],
}
impl Waves {
    const COUNT: usize = 192;
    /// From the longest to the shortest, in megaparsecs.
    const LENGTHS: [f64; 2] = [700.0, 9.0];
    /// What is smaller than this has fallen together long ago.
    const SMOOTH: f64 = 3.0;
    /// No galaxy has come from further away along any axis.
    const FURTHEST: f64 = 24.0;

    /// O(waves).
    fn new() -> Self {
        // How much stronger waves of some length are than the longest ones, by Bardeen, Bond, Kaiser,
        // and Szalay, "The Statistics of Peaks of Gaussian Random Fields", 1986, for a universe with
        // the matter that ours has.
        const HUBBLE: f64 = 0.7;
        const SHAPE: f64 = 0.21;
        let power = |wave: f64| {
            let q = wave / (HUBBLE * SHAPE);
            let sum = 1.0 + 3.89 * q + (16.1 * q).powi(2) + (5.46 * q).powi(3) + (6.71 * q).powi(4);
            let slower = (1.0 + 2.34 * q).ln() / (2.34 * q) * sum.powf(-0.25);
            wave.powf(0.96) * slower * slower * wave.powi(3) / (2.0 * PI * PI)
        };
        // The mean of balls that are 8 / 0,7 megaparsecs wide differs by 0,81 from the usual.
        let step = 0.01;
        let within: f64 = (0..1200)
            .map(|index| {
                let wave = (1e-4f64.ln() + step * f64::from(index)).exp();
                let across = wave * 8.0 / HUBBLE;
                let ball = 3.0 * (across.sin() - across * across.cos()) / across.powi(3);
                power(wave) * ball * ball * step
            })
            .sum();
        let strength = 0.81 * 0.81 / within;
        let ends = Self::LENGTHS.map(|length| (2.0 * PI / length).ln());
        let step = (ends[1] - ends[0]) / Self::COUNT as f64;
        let mut random = Random::new(&[4]);
        let mut waves = Self {
            turns: [[0.0; Self::COUNT]; 3],
            begin: [0.0; Self::COUNT],
            carried: [[0.0; Self::COUNT]; 3],
            gathered: [0.0; Self::COUNT],
        };
        for index in 0..Self::COUNT {
            let wave = (ends[0] + step * (index as f64 + random.share())).exp();
            // Around the universe, each has a whole number of turns.
            let around = width() * wave / (2.0 * PI);
            let turns = random.direction().map(|way| (way * around).round());
            let way = unit(turns);
            let left = (-(wave * Self::SMOOTH).powi(2)).exp();
            let more = (2.0 * strength * power(wave) * left * step).sqrt();
            waves.begin[index] = random.share();
            waves.gathered[index] = more;
            for axis in 0..3 {
                waves.turns[axis][index] = turns[axis] / width();
                waves.carried[axis][index] = way[axis] * more / wave;
            }
        }
        waves
    }
}
vectorised! {
    /// How far a galaxy has come that was at some place in the beginning, and how much more matter there
    /// was than usual. O(waves).
    fn flow(waves: &Waves, place: Vector) -> (Vector, f64) {
        /// The sine of so many turns.
        #[inline(always)]
        fn sine(turns: f64) -> f64 {
            // Adding that and taking it away again leaves whole numbers.
            const WHOLE: f64 = 6_755_399_441_055_744.0;
            let left = turns - ((turns + WHOLE) - WHOLE);
            // No turn of more than a quarter, as the sine is the same on both sides of that.
            let folded = 0.25 - (left.abs() - 0.25).abs();
            let angle = 2.0 * PI * folded;
            let square = angle * angle;
            let series = 1.0 - square / 6.0
                * (1.0 - square / 20.0 * (1.0 - square / 42.0 * (1.0 - square / 72.0)));
            angle * series * left.signum()
        }
        let mut sums = [[0.0; 8]; 4];
        for first in (0..Waves::COUNT).step_by(8) {
            for lane in 0..8 {
                let index = first + lane;
                let turns = waves.begin[index]
                    + place[0] * waves.turns[0][index]
                    + place[1] * waves.turns[1][index]
                    + place[2] * waves.turns[2][index];
                let (along, more) = (sine(turns), sine(turns + 0.25));
                for axis in 0..3 {
                    sums[axis][lane] += along * waves.carried[axis][index];
                }
                sums[3][lane] -= more * waves.gathered[index];
            }
        }
        let [x, y, z, more] = sums.map(|sum| sum.iter().sum());
        ([x, y, z], more)
    }
}

impl Default for Universe {
    /// The only one that there is. O(waves).
    fn default() -> Self {
        let waves = Waves::new();
        // The mean square of how much more matter there is than usual.
        let unevenness = 0.5 * waves.gathered.iter().map(|more| more * more).sum::<f64>();
        Self {
            classes: array::from_fn(|index| Class::new(index, unevenness)),
            waves,
        }
    }
}
impl Universe {
    /// From how many megaparsecs the brightest galaxies of a class have some magnitude, if light can
    /// have come from there. O(1).
    pub fn visibility(&self, class: usize, faintest: f64) -> f64 {
        (1e-6 * visibility(self.classes[class].brightest, faintest)).min(horizon())
    }
    /// A galaxy near some place in the universe. Each has the better a chance the more stars it has.
    /// O(cells * waves).
    pub fn any(&self, random: &mut Random) -> Galaxy {
        let place = Location::any(random);
        let stars = |class: &Class| -> f64 {
            let stars = |(_, log, count): &(Kind, f64, f64)| count * 10f64.powf(*log);
            class.kinds.iter().map(stars).sum()
        };
        let mut lot = random.share() * self.classes.iter().map(stars).sum::<f64>();
        let class = self.classes.iter().find(|class| {
            lot -= stars(class);
            lot < 0.0
        });
        let class = class.unwrap_or(&self.classes[0]);
        // A ball that has a few of them on average.
        let mut reach = class.count.cbrt().recip();
        loop {
            let mut found = Vec::new();
            self.hosts(class, place, reach, &mut |galaxy| found.push(galaxy));
            if !found.is_empty() {
                return found[(random.share() * found.len() as f64) as usize];
            }
            reach *= 1.5;
        }
    }
    /// Calls `found` with every galaxy of a class within some megaparsecs, and with some further away.
    /// O(cells * waves + companions).
    pub fn galaxies(
        &self,
        class: usize,
        place: Location,
        reach: f64,
        found: &mut impl FnMut(Galaxy),
    ) {
        let logs = self.classes[class].logs;
        for (index, hosts) in self.classes[..=class].iter().enumerate() {
            self.hosts(hosts, place, reach, &mut |galaxy| {
                if index == class {
                    found(galaxy);
                }
                companions(&galaxy, logs, found);
            });
        }
    }

    /// The same for galaxies that do not belong to a larger one.
    fn hosts(&self, class: &Class, place: Location, reach: f64, found: &mut impl FnMut(Galaxy)) {
        let search = Search {
            universe: self,
            class,
            place,
            // Their companions are around them.
            reach: reach + 1.0,
        };
        // Cells of which few hold all of it.
        let widest = shift_of(search.reach + Waves::FURTHEST).ceil() as u32;
        let shift = widest.max(class.shift);
        let middle = place.cell(shift);
        for index in 0..27 {
            let beside = [index % 3, index / 3 % 3, index / 9].map(|axis| axis - 1);
            search.visit(
                shift,
                array::from_fn(|axis| middle[axis] + beside[axis]),
                found,
            );
        }
    }
}
/// Calls `found` with the galaxies that belong to a larger one and have masses between two powers of
/// ten. O(companions that are no lighter).
fn companions(host: &Galaxy, [most, least]: [f64; 2], found: &mut impl FnMut(Galaxy)) {
    /// Around how many times as much matter there is one galaxy more than there would be alone, by Zehavi
    /// and others, "Galaxy Clustering in the Completed SDSS Redshift Survey: The Dependence on Color
    /// and Luminosity", 2011.
    const MORE: f64 = 17.0;
    /// Solar masses in a cubic megaparsec, 200 times as many as the universe needs to be flat.
    const DENSE: f64 = 200.0 * 1.36e11;
    /// By how much of the way out matter gets thinner twice as fast.
    const DENSER: f64 = 8.0;
    let matter = matter_around(host.stars);
    let reach = (matter / (4.0 / 3.0 * PI * DENSE)).cbrt();
    let mut counting = Random::new(&[host.seed, 5]);
    let mut count = 0.0;
    for index in 0.. {
        // How much rarer each is than the one before.
        count -= (1.0 - counting.share()).ln();
        let stars = stars_within(matter / (MORE * count)).min(0.8 * host.stars);
        let log = stars.log10();
        if log < least {
            return;
        }
        if log >= most {
            continue;
        }
        let mut random = Random::new(&[host.seed, 6, index]);
        // Of the matter within some distance, by Navarro, Frenk, and White, "The Structure of Cold Dark
        // Matter Halos", 1996.
        let inside = |away: f64| (1.0 + away).ln() - away / (1.0 + away);
        let share = random.share() * inside(DENSER);
        let (mut near, mut far) = (0.0, DENSER);
        for _ in 0..16 {
            let middle = 0.5 * (near + far);
            if inside(middle) < share {
                near = middle;
            } else {
                far = middle;
            }
        }
        let away = (near / DENSER).max(0.06) * reach * MEGAPARSEC;
        let way = random.direction().map(|axis| axis * away);
        found(Galaxy {
            seed: random.bits(63),
            middle: host.middle.beside(way),
            kind: companion_kind(matter, log, &mut random),
            stars,
        });
    }
}
/// The kind of a galaxy that belongs to a larger one, which has so much matter. O(1).
fn companion_kind(matter: f64, log: f64, random: &mut Random) -> Kind {
    /// Which share of them has lost its gas around a galaxy like ours, for powers of ten of their mass. The
    /// first six are from table A.1 of Geha and others, "The SAGA Survey. IV.", 2024, and the others
    /// from figure 3 of Wetzel, Tinker, and Conroy, "Galaxy evolution in groups and clusters: star
    /// formation rates, red sequence fractions, and the persistent bimodality", 2012.
    const OLD: [[f64; 2]; 10] = [
        [6.95, 0.79],
        [7.31, 0.56],
        [7.57, 0.41],
        [8.15, 0.26],
        [8.62, 0.16],
        [9.38, 0.14],
        [9.9, 0.30],
        [10.3, 0.41],
        [10.7, 0.61],
        [11.1, 0.85],
    ];
    /// By how much larger it is for ten times as much matter, by the same figure.
    const LOST: f64 = 0.13;
    let next = (OLD.iter().position(|[most, _]| log < *most)).unwrap_or(OLD.len() - 1);
    let [from, to] = [OLD[next.max(1) - 1], OLD[next.max(1)]];
    let way = ((log - from[0]) / (to[0] - from[0])).clamp(0.0, 1.0);
    let old = from[1] + way * (to[1] - from[1]) + LOST * (matter.log10() - 12.0);
    // Heavier ones may stop making stars long before their arms are gone. With this, there are as many
    // without arms as [`alone`] tells.
    let old = old * (1.0 - 0.4 * ((log - 9.0) / 0.7).clamp(0.0, 1.0));
    if random.share() < old {
        return if random.share() < round_share(log) {
            Kind::Elliptical
        } else {
            Kind::Lenticular
        };
    }
    // As many as among all others.
    let spirals = ((log - 8.5) / 1.7).clamp(0.0, 1.0);
    if random.share() < spirals {
        Kind::Spiral
    } else {
        Kind::Irregular
    }
}

/// For the galaxies of a class around some place.
struct Search<'a> {
    universe: &'a Universe,
    class: &'a Class,
    place: Location,
    reach: f64,
}
impl Search<'_> {
    /// Goes through a cell with an edge of 2^`shift` steps.
    fn visit(&self, shift: u32, cell: [i64; 3], found: &mut impl FnMut(Galaxy)) {
        /// By how many parts of the way between two places the ways from there differ at most, but for
        /// next to none.
        const APART: f64 = 2.5;
        let class = self.class;
        let corner = Location::of_cell(shift, cell);
        let begin = corner
            .from(Location::default())
            .map(|axis| axis / MEGAPARSEC);
        let near = corner.from(self.place).map(|axis| axis / MEGAPARSEC);
        let edge = 2f64.powi(shift as i32 - 32) / MEGAPARSEC;
        // Of a ball around the cell.
        let radius = 0.5 * 3f64.sqrt() * edge;
        let [middle, way] = [begin, near].map(|corner| corner.map(|axis| axis + 0.5 * edge));
        let furthest = 3f64.sqrt() * Waves::FURTHEST;
        if length(way) > self.reach + radius + furthest {
            return;
        }
        if APART * radius < furthest {
            let (carried, _) = flow(&self.universe.waves, middle);
            if length(sum([(1.0, way), (1.0, carried)])) > self.reach + (1.0 + APART) * radius {
                return;
            }
        }
        if shift > class.shift {
            for half in 0..8 {
                let cell = array::from_fn(|axis| 2 * cell[axis] + (half >> axis & 1));
                self.visit(shift - 1, cell, found);
            }
            return;
        }
        /// No place has more than so many times as many as usual.
        const MOST: f64 = 6.0;
        // Cells beyond half of the universe are those on the other side.
        let [x, y, z] = corner.cell(shift).map(|axis| axis as u64);
        let mut random = Random::new(&[6, class.index, x, y, z]);
        for _ in 0..random.count(MOST * class.count * edge.powi(3)) {
            let place = begin.map(|axis| axis + random.share() * edge);
            let (lot, seed) = (random.share(), random.bits(63));
            let (carried, more) = flow(&self.universe.waves, place);
            let [gathering, usual] = class.gathering;
            if lot * MOST > (gathering * more + usual).exp() {
                continue;
            }
            let place = sum([(1.0, place), (1.0, carried)]);
            let (kind, log) = class.any(&mut Random::new(&[seed]));
            found(Galaxy {
                seed,
                middle: Location::default().beside(place.map(|axis| axis * MEGAPARSEC)),
                kind,
                stars: 10f64.powf(log),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// All of a class whose middles are within some megaparsecs from a place.
    fn around(universe: &Universe, class: usize, place: Location, reach: f64) -> Vec<Galaxy> {
        let mut found = Vec::new();
        universe.galaxies(class, place, reach, &mut |galaxy| {
            if length(galaxy.middle.from(place)) < reach * MEGAPARSEC {
                found.push(galaxy);
            }
        });
        found
    }

    #[test]
    fn about_two_trillion_galaxies_are_within_the_horizon() {
        let universe = Universe::default();
        let mut random = Random::new(&[9]);
        let of_class = |class: &Class| {
            let count = 100;
            let mut companies = 0;
            for seed in 0..count {
                let (kind, log) = class.any(&mut random);
                let host = Galaxy {
                    seed,
                    middle: Location::default(),
                    kind,
                    stars: 10f64.powf(log),
                };
                companions(&host, [HEAVIEST, LIGHTEST], &mut |_| companies += 1);
            }
            class.count * (1.0 + f64::from(companies) / count as f64)
        };
        let density: f64 = universe.classes.iter().map(of_class).sum();
        let all = density * 4.0 / 3.0 * PI * horizon().powi(3);
        assert!((1.6e12..2.4e12).contains(&all), "{all:e}");
    }

    #[test]
    fn there_are_as_many_of_each_kind_as_close_to_us() {
        // Each galaxy that does not belong to another stands for all of its class.
        let universe = Universe::default();
        let mut random = Random::new(&[6]);
        let mut counts = [0.0; 3];
        for class in &universe.classes {
            for seed in 0..300 {
                let (kind, log) = class.any(&mut random);
                let host = Galaxy {
                    seed,
                    middle: Location::default(),
                    kind,
                    stars: 10f64.powf(log),
                };
                let mut count = |galaxy: &Galaxy| {
                    if galaxy.stars > 6e9 {
                        let kind = match galaxy.kind {
                            Kind::Elliptical => 0,
                            Kind::Lenticular => 1,
                            _ => 2,
                        };
                        counts[kind] += class.count;
                    }
                };
                count(&host);
                companions(&host, [HEAVIEST, 9.7], &mut |galaxy| count(&galaxy));
            }
        }
        let all: f64 = counts.iter().sum();
        let shares = counts.map(|count| count / all);
        for (share, counted) in shares.iter().zip([0.08, 0.22, 0.70]) {
            assert!((share - counted).abs() < 0.03, "{shares:?}");
        }
    }

    #[test]
    fn the_same_galaxies_are_there_from_wherever_anyone_looks() {
        let universe = Universe::default();
        let place = Location::any(&mut Random::new(&[2]));
        // Also across the seam where the numbers of places begin again.
        for place in [place, Location::of_cell(127, [1, 0, 0])] {
            for (class, reach) in [(2, 60.0), (9, 12.0)] {
                let here = around(&universe, class, place, reach);
                assert!(here.len() > 10, "{class}: {}", here.len());
                let beside = place.beside([0.0, 0.7 * reach * MEGAPARSEC, 0.0]);
                let there = around(&universe, class, beside, 2.0 * reach);
                let there: HashSet<_> = there.iter().map(|galaxy| galaxy.seed).collect();
                assert!(here.iter().all(|galaxy| there.contains(&galaxy.seed)));
                let seeds: HashSet<_> = here.iter().map(|galaxy| galaxy.seed).collect();
                assert_eq!(seeds.len(), here.len());
            }
        }
    }

    #[test]
    fn galaxies_gather_and_leave_voids_between_them() {
        let universe = Universe::default();
        let mut random = Random::new(&[3]);
        let counts: Vec<_> = (0..60)
            .map(|_| around(&universe, 7, Location::any(&mut random), 8.0).len() as f64)
            .collect();
        let mean = counts.iter().sum::<f64>() / counts.len() as f64;
        let square = counts
            .iter()
            .map(|count| (count - mean).powi(2))
            .sum::<f64>();
        let spread = (square / counts.len() as f64).sqrt();
        // By chance alone, it would be the square root of the mean.
        assert!(spread > 3.0 * mean.sqrt(), "{mean} {spread}");
    }

    #[test]
    fn no_galaxy_is_brighter_than_its_class_can_be() {
        let universe = Universe::default();
        let mut random = Random::new(&[4]);
        for class in 0..CLASSES {
            let place = Location::any(&mut random);
            let mut reach = 1.0;
            while around(&universe, class, place, reach).len() < 100 {
                reach *= 1.3;
            }
            for galaxy in around(&universe, class, place, reach) {
                // At 10 parsecs, but not closer than galaxies can be told from dots.
                let light = brightness(galaxy.light(0.01).unwrap()) * (0.01 / 1e-5f64).powi(2);
                let magnitude = -2.5 * light.log10();
                let most = universe.classes[class].brightest;
                assert!(magnitude > most - 0.05, "{class}: {magnitude} {most}");
            }
        }
    }

    #[test]
    fn far_away_galaxies_are_younger_and_redder() {
        let galaxy = Galaxy {
            kind: Kind::Elliptical,
            ..Universe::default().any(&mut Random::new(&[5]))
        };
        let near = galaxy.light(1.0).unwrap();
        let far = galaxy.light(6000.0).unwrap();
        assert!(far[2] / far[0] < 0.6 * near[2] / near[0]);
        assert!(brightness(far) < brightness(near) / 6000f64.powi(2));
        assert!(galaxy.light(1.01 * horizon()).is_none());
    }
}
