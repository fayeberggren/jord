//! How the gas of a galaxy gathers into clouds, and these into stars.
//!
//! Gas goes around the middle of a galaxy faster than the arms do, or slower far out. Where it runs
//! into an arm, it gathers into clouds. These turn a small part of themselves into stars, which blow
//! the rest apart. Everything is then carried on around the galaxy, away from the arm. What is
//! closer to the middle overtakes what is further out, so that every group is drawn out into a
//! streak. This makes many such groups at random and moves each to where it is now, which leaves
//! dust on the inner edge of an arm, hydrogen that young stars light up behind that, and blue stars
//! that fade away towards the next arm. In a galaxy without arms, groups begin anywhere.
//!
//! Lengths are in parsecs, times in millions of years, and masses in those of the sun. Turns are in
//! radians from the galaxy's first axis, in the direction in which it turns.

use crate::{
    galaxy::{Arm, Build},
    random::Random,
};
use std::{array, f64::consts::TAU};

/// From 0 at the first end to 1 at the other. O(1).
pub fn smoothstep([begin, end]: [f64; 2], x: f64) -> f64 {
    let share = ((x - begin) / (end - begin)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// How many solar masses of gas are above a square parsec around the sun, and how many of them become
/// stars in a million years.
pub const SUN_GAS: f64 = 12.2;
pub const SUN_BIRTHS: f64 = 0.002_54;
/// How much of the atomic gas is what is left of clouds. The rest is spread evenly.
pub const DISSOLVED: f64 = 0.55;

/// Over which share of its distance from the middle an arm begins at its inner end and fades at its
/// outer one.
const BEGINS: f64 = 0.1;
const FADES: f64 = 0.35;
/// Steps between the places for which [`Arms`] knows the turn of each.
const STEPS: usize = 512;
/// Where each arm of a galaxy is at any distance from the middle.
pub struct Arms<'a> {
    build: &'a Build,
    /// Where the first one begins, and where the last one ends.
    ends: [f64; 2],
    /// Turns at even steps of the logarithm of the distance.
    turns: Vec<[f64; STEPS + 1]>,
}
impl<'a> Arms<'a> {
    /// O(steps * places).
    pub fn new(build: &'a Build) -> Self {
        let radii = || (build.arms.iter()).flat_map(|arm| arm.places.iter().map(|place| place[1]));
        let ends = [
            0.8 * radii().fold(1e9, f64::min),
            1.3 * radii().fold(1.0, f64::max),
        ];
        let turns = |arm: &Arm| {
            let curve = Curve::through(&arm.places);
            array::from_fn(|step| {
                let share = step as f64 / STEPS as f64;
                curve.at(ends[0].ln() + (ends[1] / ends[0]).ln() * share)
            })
        };
        Self {
            build,
            ends,
            turns: build.arms.iter().map(turns).collect(),
        }
    }
    /// The turn of an arm at some distance from the middle, and by how much that changes with the
    /// logarithm of the distance. O(1).
    fn turn(&self, arm: usize, radius: f64) -> [f64; 2] {
        let whole = (self.ends[1] / self.ends[0]).ln();
        let share = (radius / self.ends[0]).ln() / whole;
        let step = (share * STEPS as f64).clamp(0.0, STEPS as f64 - 1e-6);
        let [before, after] = [0, 1].map(|next| self.turns[arm][step as usize + next]);
        let slope = (after - before) * STEPS as f64 / whole;
        [before + (after - before) * step.fract(), slope]
    }
    /// How much gas gathers in an arm at some distance from the middle.
    fn strength(&self, arm: usize, radius: f64) -> f64 {
        let Arm {
            places, strength, ..
        } = &self.build.arms[arm];
        let [first, last] = [places[places.len() - 1][1], places[0][1]];
        let begun = ((radius / first - 1.0) / BEGINS + 0.5).clamp(0.0, 1.0);
        let left = ((1.0 - radius / last) / FADES + 0.5).clamp(0.0, 1.0);
        strength * begun.min(left)
    }
    /// How many times as many old stars as the mean at that distance there are at a place. O(arms).
    pub fn old_stars(&self, radius: f64, turn: f64) -> f64 {
        /// How wide an arm is, relative to the way from each to the next.
        const WIDTH: f64 = 0.15;
        let arms = 0..self.build.arms.len();
        let all: f64 = (arms.clone()).map(|arm| self.strength(arm, radius)).sum();
        let width = WIDTH * TAU / all.max(1.0);
        // How much of the way around arms take up, and how many more stars are in them than there would
        // be without any.
        let covered = WIDTH * TAU.sqrt();
        let contrast = self.build.contrast;
        let more = (contrast - 1.0) / (1.0 - covered + covered * contrast);
        let in_arms = |arm: usize| {
            let aside = (turn - self.turn(arm, radius)[0]).rem_euclid(TAU);
            let way = aside.min(TAU - aside) / width;
            self.strength(arm, radius) * ((-0.5 * way * way).exp() - width / TAU.sqrt())
        };
        let one_side = 1.0 + self.build.one_side(radius) * (turn - self.build.side(radius)).cos();
        one_side * (1.0 + more * arms.map(in_arms).sum::<f64>()).max(0.0)
    }
    /// One of the arms that gas gathers in at some distance from the middle, at random.
    fn any(&self, radius: f64, random: &mut Random) -> Option<usize> {
        let arms = 0..self.build.arms.len();
        let all: f64 = (arms.clone()).map(|arm| self.strength(arm, radius)).sum();
        let mut lot = random.share() * all;
        let found = arms.clone().position(|arm| {
            lot -= self.strength(arm, radius);
            lot < 0.0
        });
        found.filter(|_| all > 0.02)
    }
}
/// A smooth curve through some places that never turns back between them.
struct Curve {
    /// Logarithms of the distance from the middle, turns, and how these change with the first.
    knots: Vec<[f64; 3]>,
}
impl Curve {
    /// O(places).
    fn through(places: &[[f64; 2]]) -> Self {
        let mut knots: Vec<_> = (places.iter().rev())
            .map(|[degrees, radius]| [radius.ln(), degrees.to_radians(), 0.0])
            .collect();
        let slopes: Vec<_> = (knots.windows(2))
            .map(|ends| (ends[1][1] - ends[0][1]) / (ends[1][0] - ends[0][0]))
            .collect();
        for (index, knot) in knots.iter_mut().enumerate() {
            let before = slopes[index.saturating_sub(1)];
            let after = slopes[index.min(slopes.len() - 1)];
            knot[2] = 2.0 * before * after / (before + after);
        }
        Self { knots }
    }
    /// O(places).
    fn at(&self, x: f64) -> f64 {
        let next = (self.knots.partition_point(|knot| knot[0] < x)).clamp(1, self.knots.len() - 1);
        let [first, last] = [self.knots[next - 1], self.knots[next]];
        let width = last[0] - first[0];
        let share = (x - first[0]) / width;
        // Beyond its ends, it goes on straight.
        if !(0.0..=1.0).contains(&share) {
            let end = if share < 0.0 { first } else { last };
            return end[1] + end[2] * (x - end[0]);
        }
        let left = 1.0 - share;
        first[1] * (1.0 + 2.0 * share) * left * left
            + first[2] * width * share * left * left
            + last[1] * share * share * (3.0 - 2.0 * share)
            - last[2] * width * share * share * left
    }
}

/// Maps show the whole plane of the disc in a circle, as there is no place where a galaxy ends: what is
/// far from the middle is drawn closer to it, so that no place is as far as `reach`. Around the
/// middle, everything is as large as in truth. No two places are further apart on a map than in
/// truth. O(1).
pub fn on_map([x, y]: [f64; 2], reach: f64) -> [f64; 2] {
    let scale = (1.0 + (x * x + y * y) / (reach * reach)).sqrt().recip();
    [x * scale, y * scale]
}
/// The other way around. Beside the circle, it is some place that is very far away. O(1).
pub fn from_map([x, y]: [f64; 2], reach: f64) -> [f64; 2] {
    let left = 1.0 - (x * x + y * y) / (reach * reach);
    let scale = left.max(1e-6).sqrt().recip();
    [x * scale, y * scale]
}
/// Where the middle of a texel is on a map that has so many along each edge. O(1).
pub fn texel_middle(index: usize, edge: usize, reach: f64) -> [f64; 2] {
    [index % edge, index / edge].map(|axis| ((axis as f64 + 0.5) / edge as f64 * 2.0 - 1.0) * reach)
}

/// A map of how something is spread over the disc, seen from above.
pub struct Layer {
    values: Vec<f32>,
    edge: usize,
    reach: f64,
}
impl Layer {
    /// O(texels).
    pub fn new(edge: usize, reach: f64, value: impl Fn([f64; 2]) -> f32) -> Self {
        Self {
            values: (0..edge * edge)
                .map(|index| value(from_map(texel_middle(index, edge, reach), reach)))
                .collect(),
            edge,
            reach,
        }
    }
    /// The texel that a place on the map is in, and how far into it.
    fn texel(&self, [x, y]: [f64; 2]) -> [f32; 2] {
        [x, y].map(|way| ((way / self.reach + 1.0) * 0.5 * self.edge as f64) as f32)
    }
    /// At a place on the map, between the four closest texels. O(1).
    pub fn at(&self, place: [f64; 2]) -> f32 {
        let most = self.edge as f32 - 1.001;
        // Not `clamp`, whose check of a limit that varies writes both as text.
        let [x, y] = self.texel(place).map(|way| (way - 0.5).max(0.0).min(most));
        let first = y as usize * self.edge + x as usize;
        let [above, below] = [first, first + self.edge].map(|row| {
            let [left, right] = [self.values[row], self.values[row + 1]];
            left + (right - left) * x.fract()
        });
        above + (below - above) * y.fract()
    }
    /// Adds something at a distance from the middle and a turn. The map shows how much of it there is
    /// above each square parsec. O(1).
    fn add(&mut self, [radius, turn]: [f64; 2], amount: f64) {
        let (sine, cosine) = turn.sin_cos();
        let shrunk = 1.0 + (radius / self.reach).powi(2);
        let on_map = radius / shrunk.sqrt();
        let [x, y] = self.texel([on_map * cosine, -on_map * sine]);
        let area = (2.0 * self.reach / self.edge as f64 * shrunk).powi(2);
        self.values[y as usize * self.edge + x as usize] += (amount / area) as f32;
    }
    /// Spreads what is in each texel to the ones around it, some times. O(texels * times).
    fn soften(&mut self, times: usize) {
        let edge = self.edge;
        for _ in 0..times {
            for row in self.values.chunks_exact_mut(edge) {
                let mut before = row[0];
                for x in 0..edge {
                    let here = row[x];
                    row[x] = 0.25 * (before + row[(x + 1).min(edge - 1)]) + 0.5 * here;
                    before = here;
                }
            }
            let mut before = self.values[..edge].to_vec();
            for y in 0..edge - 1 {
                let (rows, below) = self.values.split_at_mut((y + 1) * edge);
                let row = &mut rows[y * edge..];
                for ((value, before), below) in row.iter_mut().zip(&mut before).zip(below) {
                    let here = *value;
                    *value = 0.25 * (*before + *below) + 0.5 * here;
                    *before = here;
                }
            }
        }
    }
}

/// Clouds or stars that have begun together.
struct Group {
    /// Where its gas has run into an arm. The turn is as if the arms had stood where they are now.
    radius: f64,
    turn: f64,
    mass: f64,
    /// By how much the turn changes with the logarithm of the distance from the middle, along the arm.
    slope: f64,
    /// How far apart its parts are at first, across the arm and along it.
    size: [f64; 2],
    /// How long ago that was.
    age: f64,
}
/// How groups of a kind come to be.
struct Origin<D: Fn(f64) -> f64> {
    seed: u64,
    /// From the lightest to the heaviest. Of twice as heavy ones there are half as many.
    masses: [f64; 2],
    /// The mass of all of them above a square parsec at some distance from the middle.
    density: D,
}
/// A mass between the lightest and the heaviest.
fn any_mass(masses: [f64; 2], random: &mut Random) -> f64 {
    let [lightest, heaviest] = masses.map(f64::recip);
    (lightest - (lightest - heaviest) * random.share()).recip()
}
/// What the parts of all groups of a galaxy have in common.
pub struct Groups<'a> {
    build: &'a Build,
    arms: &'a Arms<'a>,
    /// Along each edge of the maps with the smallest details.
    edge: usize,
    reach: f64,
    /// Only one in so many of the light groups is there, and only one in so many parts of each, for
    /// maps without small details. Each of those stands for that many.
    rare: u64,
}
impl<'a> Groups<'a> {
    pub fn new(build: &'a Build, arms: &'a Arms<'a>, edge: usize, reach: f64, rare: u64) -> Self {
        Self {
            build,
            arms,
            edge,
            reach,
            rare,
        }
    }
    /// Calls `found` with each group, which has no size or age yet, with how many it stands for, and
    /// with random numbers for the rest. O(groups * arms).
    fn begin<D: Fn(f64) -> f64>(
        &self,
        origin: Origin<D>,
        mut found: impl FnMut(Group, f64, &mut Random),
    ) {
        const RINGS: usize = 1024;
        /// Without an arm, what goes around the middle draws clouds out at about 25 degrees.
        const FREE_SLOPE: f64 = -2.1;
        /// All of so many groups are always there.
        const FEW: u64 = 20_000;
        /// There are no more groups than that.
        const MOST: f64 = 300_000.0;
        let Build {
            disc, apart, swept, ..
        } = self.build;
        let innermost = swept[0].max(0.0);
        let ring = (12.5 * disc.length - innermost) / RINGS as f64;
        let mut within = [0.0; RINGS + 1];
        for index in 0..RINGS {
            let radius = innermost + ring * (index as f64 + 0.5);
            within[index + 1] = within[index] + TAU * radius * ring * (origin.density)(radius);
        }
        let all = within[RINGS];
        let [lightest, heaviest] = origin.masses;
        let mean = (heaviest / lightest).ln() / (lightest.recip() - heaviest.recip());
        let mut chance = Random::new(&[self.build.seed, origin.seed]);
        let whole = (all / mean + chance.share()) as u64;
        let count = (whole as f64).min(MOST) as u64;
        // Compared with a galaxy as large as ours.
        let size = disc.length / 2600.0;
        for index in 0..count {
            let mut random = Random::new(&[self.build.seed, origin.seed, index]);
            let random = &mut random;
            let mass = any_mass(origin.masses, random);
            let is_light = mass < 30.0 * lightest && count > FEW;
            if is_light && !index.is_multiple_of(self.rare) {
                continue;
            }
            let stands_for = if is_light { self.rare as f64 } else { 1.0 };
            let lot = random.share() * all;
            let index = within.partition_point(|sum| *sum <= lot).clamp(1, RINGS);
            let share = (lot - within[index - 1]) / (within[index] - within[index - 1]);
            let radius = innermost + ring * ((index - 1) as f64 + share);
            let anywhere = random.share() < *apart;
            let arm = self.arms.any(radius, random).filter(|_| !anywhere);
            // Where there is no order, there are more to one side, which is another one further out.
            let free = TAU * random.share();
            let free = free - self.build.one_side(radius) * (free - self.build.side(radius)).sin();
            // By how much arms are wide where they begin to form stars. The width that is measured,
            // also by Reid and others, comes from how far these have moved on since.
            let width = 0.45 * size * (336.0 + 0.036 * (radius / size - 8150.0)).max(120.0);
            let group = Group {
                radius: (radius + width * random.normal()).max(0.01 * disc.length),
                turn: arm.map_or(free, |arm| self.arms.turn(arm, radius)[0]),
                mass,
                slope: arm.map_or(FREE_SLOPE, |arm| self.arms.turn(arm, radius)[1]),
                size: [0.0; 2],
                age: 0.0,
            };
            found(group, stands_for * whole as f64 / count as f64, random);
        }
    }
    /// Calls `found` with where parts of a group are now, by distance from the middle and turn, and
    /// the mass of each. They have moved for `time` since they left it at random speeds of about
    /// `speed`. O(parts).
    fn part(
        &self,
        group: &Group,
        (mass, speed, time): (f64, f64, f64),
        random: &mut Random,
        mut found: impl FnMut([f64; 2], f64),
    ) {
        /// Groups are made of smaller ones, these of still smaller ones, and those of parts: how many
        /// of each there are, and by how much of the whole group's size they are apart.
        const WITHIN: [(u32, f64); 3] = [(12, 0.8), (144, 0.5), (u32::MAX, 0.33)];
        /// Of fewer parts, no shape can be seen.
        const LEAST: f64 = 6.0;
        let turning = &self.build.turning;
        // Every part swings around a circle on which it would stay forever: Binney and Tremaine,
        // "Galactic Dynamics", 2008, chapter 3.2.3.
        let swing = turning.swing(group.radius);
        let further = 2.0 * turning.at(group.radius) / (swing * swing);
        let (sine, cosine) = (swing * time).sin_cos();
        // Of a parsec along the arm: how much of it leads outwards, and how much around the middle.
        let away = [1.0, group.slope].map(|way| way / group.slope.hypot(1.0));
        // Away from the middle and along the turn, and how fast it is in both.
        let mut aside = [[0.0; 4]; WITHIN.len()];
        let all = group.mass / mass;
        let shown = (all / self.rare as f64).max(all.min(LEAST)).ceil() as u32;
        let share = group.mass / f64::from(shown);
        for index in 0..shown {
            for (aside, (groups, share)) in aside.iter_mut().zip(WITHIN) {
                if index % (shown / groups).max(1) == 0 {
                    *aside = array::from_fn(|_| share * random.normal());
                }
            }
            let [out, along, fast_out, fast_along]: [f64; 4] =
                array::from_fn(|axis| aside.iter().map(|aside| aside[axis]).sum());
            let (beside, forth) = (group.size[0] * out, group.size[1] * along);
            let begin = group.radius + away[0] * forth - away[1] * beside;
            let circle = (begin + speed * fast_along * further).max(0.05 * group.radius);
            let radius = circle + (begin - circle) * cosine + speed * fast_out / swing * sine;
            let turn = group.turn
                + (away[1] * forth + away[0] * beside) / group.radius
                + (turning.at(circle) - turning.arms) * group.age;
            found([radius.abs(), turn], share);
        }
    }
}

/// For how long stars are followed. By then, their light is spread evenly.
const FOLLOWED: f64 = 170.0;
/// How long after gas has run into an arm its first stars begin to shine, and its last ones.
const BIRTH: [f64; 2] = [5.0, 23.0];
/// How old stars are at most that make hydrogen shine.
const HOT: f64 = 5.0;
/// How many times the mass of such stars is still around them, of the cloud that they come from.
const LEFT: f64 = 20.0;
/// The solar masses of gas above a square parsec around so much shining hydrogen as in a [`Layer`].
pub const GAS_AROUND: f64 = LEFT * HOT * SUN_BIRTHS;
/// How bright stars of one mass that have formed together are at some age. They fade with about this
/// power of it once the first ones are gone. O(1).
fn brightness(age: f64) -> f64 {
    const FADING: f64 = -0.7;
    (age.max(HOT) / HOT).powf(FADING)
}

/// What makes up the arms.
pub struct Clouds {
    /// The light of stars that are too young to have spread evenly, relative to that around the sun
    /// on average: that of the youngest, and that of all others.
    pub young: Layer,
    pub faded: Layer,
    /// That of hydrogen around the youngest of them.
    pub hydrogen: Layer,
    /// Solar masses of gas above a square parsec: in clouds that form stars, and what is left of
    /// such clouds.
    pub molecular: Layer,
    pub atomic: Layer,
}
impl Clouds {
    /// O(parts of all groups + texels).
    pub fn new(groups: &Groups) -> Self {
        let layer = |width: usize| Layer {
            values: vec![0.0; (groups.edge / width).pow(2)],
            edge: groups.edge / width,
            reach: groups.reach,
        };
        let mut clouds = Self {
            young: layer(1),
            faded: layer(4),
            hydrogen: layer(1),
            molecular: layer(1),
            atomic: layer(2),
        };
        let Self {
            young,
            faded,
            hydrogen,
            molecular,
            atomic,
        } = &mut clouds;
        std::thread::scope(|scope| {
            scope.spawn(|| groups.form_stars([young, faded, hydrogen]));
            scope.spawn(|| groups.gather_clouds(molecular));
            groups.dissolve_clouds(atomic);
        });
        clouds
    }
}
impl Groups<'_> {
    fn form_stars(&self, [young, faded, hydrogen]: [&mut Layer; 3]) {
        /// By how much their parts drift apart, in parsecs in a million years: Wright, "OB
        /// associations and their origins", 2020.
        const DRIFT: f64 = 5.0;
        /// From this age on, no group has details as small as a texel.
        const FADED: f64 = 30.0;
        let origin = Origin {
            seed: 1,
            masses: [300.0, 3e5],
            density: |radius| FOLLOWED * self.build.births.at(radius),
        };
        // What shines around the sun above a square parsec.
        let steps = 0..FOLLOWED as u32;
        let light = steps
            .map(|step| brightness(f64::from(step) + 0.5))
            .sum::<f64>();
        let [light, hot] = [light, HOT].map(|time| time * SUN_BIRTHS);
        self.begin(origin, |mut group, count, random| {
            let shining = FOLLOWED * random.share();
            group.age = shining + BIRTH[0] + (BIRTH[1] - BIRTH[0]) * random.share();
            let size = 30.0 * (group.mass / 1e4).powf(0.4);
            group.size = [0.7 * size, 1.4 * size];
            let is_faded = shining > FADED;
            let given = count * brightness(shining) / light;
            let parts = (if is_faded { 400.0 } else { 60.0 }, DRIFT, shining);
            self.part(&group, parts, random, |place, mass| {
                let layer = if is_faded { &mut *faded } else { &mut *young };
                layer.add(place, given * mass);
                if shining < HOT {
                    hydrogen.add(place, count * mass / hot);
                }
            });
        });
        young.soften(1);
        faded.soften(2);
        hydrogen.soften(1);
    }
    /// Clouds in which stars form live for 10 to 30 million years: Chevance and others, "The
    /// lifecycle of molecular clouds in nearby star-forming disc galaxies", 2020.
    fn gather_clouds(&self, molecular: &mut Layer) {
        const LIFE: f64 = 25.0;
        let origin = Origin {
            seed: 2,
            masses: [2e4, 6e6],
            // The rest is around young stars.
            density: |radius| {
                let left = LEFT * HOT * self.build.births.at(radius);
                (self.build.in_arms(radius) * self.build.molecular.at(radius) - left).max(0.0)
            },
        };
        self.begin(origin, |mut group, count, random| {
            group.age = LIFE * random.share();
            let size = 9.0 * (group.mass / 2e4).sqrt() + 0.4 * group.age;
            group.size = [0.5 * size, 2.5 * size];
            self.part(&group, (1000.0, 2.0, group.age), random, |place, mass| {
                molecular.add(place, count * mass);
            });
        });
        self.fill_bar(molecular);
        molecular.soften(2);
    }
    /// Gas in the bar falls along two lanes, one ahead of each half of it, into a ring in the very
    /// middle: Sormani and Barnes, "Mass inflow rate into the Central Molecular Zone", 2019. Each
    /// has about 1 / 25 of all molecular gas, by Kennicutt and Evans, "Star Formation in the Milky
    /// Way and Nearby Galaxies", 2012.
    fn fill_bar(&self, molecular: &mut Layer) {
        const MASS: f64 = 1000.0;
        let bar = &self.build.bar;
        if bar.density == 0.0 {
            return;
        }
        let reach = bar.end[1] / 1.1;
        let gas = 0.04 * self.build.births_and_gas()[1];
        // Where a lane begins, along the bar and away from its long axis.
        let begin = [0.72 * reach, 0.85 * bar.size[1]];
        let mut random = Random::new(&[self.build.seed, 4]);
        let scale = reach / 5000.0;
        for is_lane in [true, false] {
            let mut left = gas;
            while left > 0.0 {
                let cloud = any_mass([2e4, 3e6], &mut random);
                left -= cloud;
                let size = 10.0 * (cloud / 2e4).powf(0.35);
                let half = TAU * 0.5 * f64::from(random.share() < 0.5);
                let share = random.share();
                let ring = scale * (150.0 + 60.0 * random.normal());
                let aside = 0.12 * bar.size[1] * random.normal();
                for _ in 0..(cloud / MASS + random.share()) as u32 {
                    let [x, y] = [(); 2].map(|()| size * random.normal());
                    let place = if is_lane {
                        // Falling draws clouds out along the lane.
                        let along = (share + 4.0 * x / begin[0]).abs();
                        let beside = begin[1] * along.sqrt() * (1.0 - 0.25 * along) + aside + y;
                        [begin[0] * along, beside]
                    } else {
                        let (sine, cosine) = (TAU * share).sin_cos();
                        [ring * cosine + x, 0.7 * ring * sine + y]
                    };
                    let turn = place[1].atan2(place[0]) + self.build.bar_turn + half;
                    molecular.add([place[0].hypot(place[1]), turn], MASS);
                }
            }
        }
    }
    /// What is left of them drifts on and gets thinner.
    fn dissolve_clouds(&self, atomic: &mut Layer) {
        const LIFE: f64 = 110.0;
        const FADING: f64 = 70.0;
        let origin = Origin {
            seed: 3,
            masses: [2e5, 2e7],
            density: |radius| self.build.in_arms(radius) * DISSOLVED * self.build.atomic.at(radius),
        };
        // How much there was of each before it began to fade.
        let once = LIFE / FADING / (1.0 - (-LIFE / FADING).exp());
        self.begin(origin, |mut group, count, random| {
            group.age = LIFE * random.share();
            let size = 60.0 * (group.mass / 2e5).sqrt().min(6.0) + 0.9 * group.age;
            group.size = [0.5 * size, 2.0 * size];
            let left = count * once * (-group.age / FADING).exp();
            self.part(&group, (8000.0, 2.0, group.age), random, |place, mass| {
                atomic.add(place, left * mass);
            });
        });
        atomic.soften(3);
    }
}
