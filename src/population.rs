//! Which stars exist.
//!
//! Like terrain, they follow from the seed of their galaxy, wherever anyone looks. Stars of similar
//! brightness form a class. For each class, the galaxy is cut into pieces that have a few of its stars
//! each, as [`crate::spread`] says, and the stars of a piece follow from the piece alone. Brighter classes
//! have fewer stars and larger pieces, so that looking up all stars that can be seen from a place takes
//! as long as there are such stars.

use crate::{
    anatomy::{Anatomy, MAP_EDGE, Middle},
    galaxy::Build,
    random::Random,
    spread::{Component, Piece, Spread},
    stellar::{self, BRIGHTEST, Population, bins, brightness},
    universe::{Location, Star},
    vector::{Vector, dot, length, sum},
    web::{Galaxy, PALETTE},
};
use std::{
    array,
    f64::consts::{LOG2_10, PI},
    ops::ControlFlow,
};

/// In metres.
pub const PARSEC: f64 = 3.085_677_581_491_367e16;
pub const CLASSES: usize = 14;
/// The faintest stars that can be seen around the sun, in magnitudes.
pub const FAINTEST: f64 = 7.5;
/// The faintest ones that can be seen where it is darkest.
const DARKEST: f64 = 15.0;
/// A place in a cell of a class's lattice takes that many bits along each axis.
const PLACE_BITS: u32 = 21;
/// Binary logarithm of steps along a cell of the brightest class. The cells of each further class
/// are half as wide.
const WIDEST_CELL: u32 = 99;
/// Pieces of a galaxy that have more stars of a part of a class than that on average are cut in two.
const MOST_STARS: f64 = 24.0;
/// Stars of a class are looked for in so many parts, the brightest ones first.
const PARTS: usize = 6;

/// From how many parsecs a star of an absolute magnitude has some other magnitude.
pub fn visibility(absolute: f64, apparent: f64) -> f64 {
    10f64.powf(0.2 * (apparent - absolute) + 1.0)
}

/// Stars of similar brightness.
#[derive(Clone, Copy, Debug)]
pub struct Class {
    index: usize,
    /// Absolute, from the brightest star to the faintest.
    magnitudes: [f64; 2],
    /// Those of each part and of each population in a cubic parsec around the sun.
    densities: [[f64; 2]; PARTS],
}
impl Class {
    /// Each is as much brighter than the next as doubles the distance from which it can be seen.
    pub fn all() -> [Self; CLASSES] {
        array::from_fn(|index| {
            // The brightest stars can be seen from two cells away.
            let brightest = |index: usize| {
                let distance = 2.0 * edge(WIDEST_CELL - index as u32);
                (FAINTEST + 5.0 - 5.0 * distance.log10()).max(BRIGHTEST)
            };
            let magnitudes = [index, index + 1].map(brightest);
            let mut class = Self {
                index,
                magnitudes,
                densities: Default::default(),
            };
            class.densities = array::from_fn(|part| {
                let part = class.part(part);
                Population::ALL.map(|population| bins(population, part).map(|bin| bin[2]).sum())
            });
            class
        })
    }
    /// The magnitudes of the stars of one part, from the brightest to the faintest.
    fn part(&self, index: usize) -> [f64; 2] {
        let [first, last] = self.magnitudes;
        [index, index + 1].map(|end| first + (last - first) * end as f64 / PARTS as f64)
    }
    /// Binary logarithm of steps along a cell.
    fn shift(&self) -> u32 {
        WIDEST_CELL - self.index as u32
    }
    /// Binary logarithm of the steps of which the way between any two stars has a whole number.
    pub fn unit(&self) -> u32 {
        self.shift() - PLACE_BITS
    }
    /// The width of its cells in parsecs.
    pub fn width(&self) -> f64 {
        edge(self.shift())
    }
    /// From how many parsecs its brightest star has a magnitude.
    pub fn visibility(&self, apparent: f64) -> f64 {
        visibility(self.magnitudes[0], apparent)
    }
    /// Whether stars of an absolute magnitude belong to it.
    pub fn has(&self, magnitude: f64) -> bool {
        (self.magnitudes[0]..self.magnitudes[1]).contains(&magnitude)
    }
}
/// The width of a cell in parsecs, from the binary logarithm of its steps.
fn edge(shift: u32) -> f64 {
    2f64.powi(shift as i32 - 32) / PARSEC
}
/// A galaxy whose stars can be told apart.
#[derive(Debug)]
pub struct Host {
    pub galaxy: Galaxy,
    axes: [Vector; 3],
    pub anatomy: Anatomy,
    pub spread: Spread,
}
/// How bright it is somewhere in a galaxy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Night {
    /// The magnitude of the faintest stars to be shown there: as eyes get used to the dark, so many can
    /// be seen anywhere, unless that takes more than [`DARKEST`].
    pub faintest: f64,
    /// The mean light of all stars in a square radian of the sky, relative to a star of magnitude zero,
    /// if no dust were in front of them.
    pub glow: f64,
}
impl Night {
    /// Far away from every galaxy.
    pub const DARKEST: Self = Self {
        faintest: DARKEST,
        glow: 0.0,
    };
}
impl Host {
    /// O(texels).
    pub fn new(galaxy: Galaxy, build: Build) -> Self {
        let anatomy = Anatomy::new(build, MAP_EDGE);
        Self {
            axes: galaxy.axes(),
            galaxy,
            spread: Spread::new(&anatomy),
            anatomy,
        }
    }
    /// In parsecs from the middle, along the galaxy's axes.
    pub fn place(&self, location: Location) -> Vector {
        let way = location.from(self.galaxy.middle).map(|axis| axis / PARSEC);
        self.axes.map(|axis| dot(way, axis))
    }
    /// The other way around.
    pub fn location(&self, [x, y, z]: Vector) -> Location {
        let [along, beside, normal] = self.axes;
        let way = sum([(x, along), (y, beside), (z, normal)]);
        self.galaxy.middle.beside(way.map(|axis| axis * PARSEC))
    }

    /// Any place, with more of them where there are more stars. O(log texels).
    pub fn any_place(&self, random: &mut Random) -> Vector {
        self.spread.any_place(random)
    }
    /// Calls `found` with every star of a class that is at least as bright as `faintest` as seen from
    /// anywhere within `spare` parsecs, until it breaks off. O(stars + pieces that may have any).
    pub fn stars(
        &self,
        class: &Class,
        location: Location,
        faintest: f64,
        spare: f64,
        found: &mut impl FnMut(Star) -> ControlFlow<()>,
    ) {
        let parts =
            (0..PARTS).filter(|part| class.densities[*part].iter().any(|dense| *dense > 0.0));
        let components = || self.spread.components.iter().enumerate();
        let searches = parts.flat_map(|part| components().map(move |found| (part, found)));
        let _ = searches
            .map(|(part, (index, component))| {
                let magnitudes = class.part(part);
                let kind = ((class.index * PARTS + part) << 8) | index;
                Search {
                    host: self,
                    component,
                    density: class.densities[part][component.population as usize],
                    magnitudes,
                    unit: class.unit(),
                    seed: Random::new(&[self.galaxy.seed, kind as u64]).bits(63),
                    place: self.place(location),
                    reach: visibility(magnitudes[0], faintest) + spare,
                    faintest,
                    spare,
                }
            })
            .filter(|search| search.density > 0.0)
            .try_for_each(|search| search.visit(&Piece::WHOLE, found));
    }

    /// How bright it is somewhere. O(1).
    pub fn night(&self, location: Location) -> Night {
        /// Stars that can be seen at once.
        const MOST: f64 = 150_000.0;
        let place = self.place(location);
        let around = Population::ALL.map(|population| Balls::new(&self.anatomy, population, place));
        let light = PALETTE.light(self.anatomy.build.warmth).map(brightness);
        let glow = around[0].light() * light[0] + around[1].light() * light[1];
        let night = |faintest: f64| Night { faintest, glow };
        let kinds: Vec<_> = (Population::ALL.into_iter())
            .flat_map(|population| {
                bins(population, [BRIGHTEST, DARKEST + 4.0])
                    .map(move |[first, last, stars]| (population, 0.5 * (first + last), stars))
            })
            .collect();
        let visible = |faintest: f64| -> f64 {
            let stars = |(population, magnitude, stars): &(Population, f64, f64)| {
                // Five magnitudes are ten times the distance.
                let distance = (0.2 * (faintest - magnitude) + 1.0) * LOG2_10;
                stars * around[*population as usize].within(distance)
            };
            kinds.iter().map(stars).sum()
        };
        if visible(DARKEST) <= MOST {
            return night(DARKEST);
        }
        let (mut brighter, mut fainter) = (DARKEST - 16.0, DARKEST);
        for _ in 0..14 {
            let middle = 0.5 * (brighter + fainter);
            if visible(middle) <= MOST {
                brighter = middle;
            } else {
                fainter = middle;
            }
        }
        night(brighter)
    }
}

/// How many stars of a population there are within any distance from a place.
struct Balls {
    /// Binary logarithms of how many there are in balls around it, relative to one cubic parsec
    /// around the sun. Each ball is twice as wide as the one before.
    inside: [f64; Self::COUNT],
}
impl Balls {
    const COUNT: usize = 21;
    /// Binary logarithm of the smallest one's radius in parsecs.
    const SMALLEST: i32 = -1;

    /// O(swarms).
    fn new(anatomy: &Anatomy, population: Population, place: Vector) -> Self {
        let radii: [f64; Self::COUNT] =
            array::from_fn(|ball| 2f64.powi(Self::SMALLEST + ball as i32));
        let mut inside = [0.0; Self::COUNT];
        if population == Population::Old {
            let mut bar = [0.0; Self::COUNT];
            for swarm in &anatomy.swarms {
                let way: [f32; 3] = array::from_fn(|axis| swarm.place[axis] - place[axis] as f32);
                let away = way.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
                let nearest = (away - swarm.radius).max(0.0);
                let across = 1.0 / (away + swarm.radius - nearest);
                // How far from the swarm's middle the place is, and how far outside.
                let aside = (away / swarm.radius).min(1.0);
                let outside = (away / swarm.radius - 1.0).clamp(0.0, 1.0);
                for (stars, radius) in bar.iter_mut().zip(radii) {
                    // How much of the swarm is in the ball, by how far the ball reaches across it:
                    // like a smaller ball within it, and like a piece cut off from outside.
                    let depth = ((radius as f32 - nearest) * across).clamp(0.0, 1.0);
                    let around = depth * (1.0 + 3.0 * aside * (1.0 - depth));
                    let cut = 3.0 - 2.0 * depth;
                    let share = depth * depth * (around + (cut - around) * outside);
                    *stars += swarm.stars * share;
                }
            }
            // Balls far smaller than swarms are filled as evenly as the space around the place.
            let even = anatomy.build.round(place);
            let swarm = 0.2 * length(place);
            for ((stars, bar), radius) in inside.iter_mut().zip(bar).zip(radii) {
                let share = (swarm / radius).log2().clamp(0.0, 1.0);
                let evenly = even * 4.0 / 3.0 * PI * radius.powi(3);
                *stars = f64::from(bar) + (evenly - f64::from(bar)) * share;
            }
        }
        let mut disc = 0.0;
        for (ball, stars) in inside.iter_mut().enumerate() {
            let within = ball.checked_sub(1).map_or(0.0, |ball| radii[ball]);
            let ends = [within, radii[ball]].map(|end| end.powi(3));
            // Half of the space between the two lies within that.
            let middle = (0.5 * (ends[0] + ends[1])).cbrt();
            let space = 4.0 / 3.0 * PI * (ends[1] - ends[0]);
            disc += space * Self::mean(anatomy, population, place, middle);
            *stars = (*stars + disc).max(1e-300).log2();
        }
        Self { inside }
    }
    /// The mean density of the disc at some distance from the place. O(1).
    fn mean(anatomy: &Anatomy, population: Population, [x, y, z]: Vector, distance: f64) -> f64 {
        /// Places on the ball: heights above the disc, and turns around its axis.
        const HEIGHTS: usize = 8;
        const TURNS: usize = 6;
        let Middle { height, thickness } = anatomy.middle([x, y]);
        let thickness = population.height() * thickness;
        if distance < 0.1 * thickness {
            return anatomy.mean_disc(population, [x, y, z], distance);
        }
        // Equal steps in height are equal parts of a ball. Closer to the disc, they are smaller.
        let ends = [-distance, distance].map(|way| ((z - height + way) / thickness).asinh());
        let step = (ends[1] - ends[0]) / HEIGHTS as f64;
        let at_height = |index: usize| {
            let place = ends[0] + (index as f64 + 0.5) * step;
            let level = height + thickness * place.sinh();
            let aside = (distance * distance - (level - z).powi(2)).max(0.0).sqrt();
            let at_turn = |turn: usize| {
                // Those at the next height are between them.
                let turn = turn as f64 + 0.5 * (index % 2) as f64;
                let (sine, cosine) = (2.0 * PI / TURNS as f64 * turn).sin_cos();
                let place = [x + aside * cosine, y + aside * sine, level];
                anatomy.mean_disc(population, place, 0.5 * distance)
            };
            let mean = (0..TURNS).map(at_turn).sum::<f64>() / TURNS as f64;
            mean * thickness * place.cosh() * step / (2.0 * distance)
        };
        (0..HEIGHTS).map(at_height).sum()
    }
    /// The mean light of all of them in a square radian, if each gives one unit one parsec away. O(1).
    fn light(&self) -> f64 {
        let shell = |ball: usize| {
            let within = ball
                .checked_sub(1)
                .map_or(0.0, |ball| self.inside[ball].exp2());
            let distance = 0.75 * 2f64.powi(Self::SMALLEST + ball as i32);
            (self.inside[ball].exp2() - within) / (distance * distance)
        };
        (0..Self::COUNT).map(shell).sum::<f64>() / (4.0 * PI)
    }
    /// The distance is a binary logarithm of parsecs. O(1).
    fn within(&self, distance: f64) -> f64 {
        let ball = distance - f64::from(Self::SMALLEST);
        if ball < 0.0 {
            return (self.inside[0] + 3.0 * ball).exp2();
        }
        let ball = ball.min(Self::COUNT as f64 - 1.001);
        let [less, more] = [0, 1].map(|next| self.inside[ball as usize + next]);
        (less + (more - less) * ball.fract()).exp2()
    }
}

/// For the stars of one part of a class in one component of a galaxy, around some place.
struct Search<'a> {
    host: &'a Host,
    component: &'a Component,
    /// How many there are in a cubic parsec around the sun.
    density: f64,
    magnitudes: [f64; 2],
    /// Places are a whole number of 2^`unit` steps apart.
    unit: u32,
    seed: u64,
    /// In parsecs from the galaxy's middle.
    place: Vector,
    /// No star of them can be seen that is further away.
    reach: f64,
    faintest: f64,
    spare: f64,
}
impl Search<'_> {
    /// Goes through a piece of the component. O(stars + pieces that may have any).
    fn visit(
        &self,
        piece: &Piece,
        found: &mut impl FnMut(Star) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        let spread = &self.host.spread;
        let stars = self.density * spread.stars(self.component, piece);
        if stars == 0.0 || spread.nearest(self.component, piece, self.place) > self.reach {
            return ControlFlow::Continue(());
        }
        // Whether a piece is cut depends on nothing but the piece, as its stars do.
        if stars > MOST_STARS
            && let Some(halves) = spread.halves(self.component, piece)
        {
            for half in &halves {
                self.visit(half, found)?;
            }
            return ControlFlow::Continue(());
        }
        let mut random = Random::new(&[self.seed, piece.path]);
        for _ in 0..random.count(stars) {
            let place = spread.place(self.component, piece, &mut random);
            let [first, last] = self.magnitudes;
            let magnitude = first + (last - first) * random.share();
            let traits = random.bits(63);
            let distance = length(sum([(1.0, place), (-1.0, self.place)]));
            if distance > visibility(magnitude, self.faintest) + self.spare {
                continue;
            }
            let exactly = self.host.location(place);
            let location = Location::of_cell(self.unit, exactly.cell(self.unit));
            let mut traits = Random::new(&[traits]);
            let population = self.component.population;
            let temperature = stellar::temperature(population, magnitude, &mut traits);
            found(Star::new(location, magnitude, temperature))?;
        }
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
impl Host {
    /// A spiral galaxy with a star like the sun in its disc at [`Location::default`], for all tests.
    pub fn some() -> std::sync::Arc<Self> {
        use std::sync::{Arc, LazyLock};
        static SOME: LazyLock<Arc<Host>> = LazyLock::new(|| {
            let mut galaxy = Galaxy {
                seed: 12,
                middle: Location::default(),
                kind: crate::galaxy::Kind::Spiral,
                stars: 5e10,
            };
            let build = galaxy.build();
            let radius = 3.0 * build.disc.length * PARSEC;
            galaxy.middle = Location::default().beside(galaxy.axes()[0].map(|axis| axis * -radius));
            Arc::new(Host::new(galaxy, build))
        });
        SOME.clone()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_galaxy_without_a_disc_has_stars_all_the_same() {
        let galaxy = Galaxy {
            kind: crate::galaxy::Kind::Elliptical,
            ..Host::some().galaxy
        };
        let host = Host::new(galaxy, galaxy.build());
        let class = &Class::all()[6];
        for away in [0.0, 1.0, 100.0] {
            let place = host.location([away * galaxy.half(), 0.0, 0.0]);
            let mut count = 0;
            host.stars(class, place, FAINTEST, 1.0, &mut |_| {
                count += 1;
                ControlFlow::Continue(())
            });
            assert!((count > 0) == (away < 50.0), "{away}: {count}");
            assert!(host.night(place).glow.is_finite());
        }
    }

    #[test]
    fn as_many_stars_are_around_a_place_as_the_estimate_says() {
        let anatomy = &Host::some().anatomy;
        let length_of_disc = anatomy.build.disc.length;
        for place in [
            [3.2 * length_of_disc, 0.0, 25.0],
            [1.7 * length_of_disc, 0.8 * length_of_disc, 0.0],
            [300.0, 100.0, 50.0],
            [50.0, -30.0, 5.0],
        ] {
            for population in Population::ALL {
                let balls = Balls::new(anatomy, population, place);
                for distance in [20.0, 200.0, 2000.0] {
                    let mut random = Random::new(&[distance as u64]);
                    let (mut sum, count) = (0.0, 200_000);
                    for _ in 0..count {
                        let way = [(); 3].map(|()| distance * (2.0 * random.share() - 1.0));
                        if length(way) < distance {
                            let at = array::from_fn(|axis| place[axis] + way[axis]);
                            sum += anatomy.density(population, at);
                        }
                    }
                    let stars = sum / f64::from(count) * (2.0 * distance).powi(3);
                    let found = balls.within(distance.log2()) / stars;
                    assert!(
                        (0.7..1.3).contains(&found),
                        "{place:?} {population:?} {distance}: {found}"
                    );
                }
            }
        }
    }
}
