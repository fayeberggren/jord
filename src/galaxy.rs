//! What a galaxy is made of.
//!
//! Everything about a galaxy follows from its kind, the mass of its stars, and a few random numbers,
//! by relations that hold for real galaxies on average. [`crate::anatomy`] makes a map of a galaxy
//! from this.
//!
//! Lengths are in parsecs, times in millions of years, and masses in those of the sun. Amounts of
//! stars are relative to the space around the sun.

use crate::{
    groups::smoothstep,
    hole::Hole,
    random::Random,
    vector::{Vector, length},
};
use std::f64::consts::PI;

/// The kinds of galaxies whose masses Moffett and others have counted, "Galaxy And Mass Assembly
/// (GAMA): the Stellar Mass Budget by Galaxy Type", 2016.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A ball of old stars that is more or less flat, with next to no gas.
    Elliptical,
    /// A disc and a bulge of old stars, with little gas and no arms.
    Lenticular,
    /// A disc with arms, and mostly with a bulge and a bar.
    Spiral,
    /// A disc full of gas without any order.
    Irregular,
    /// A small and dense one in which most stars are just being born.
    Compact,
}

/// Solar masses of stars above a square parsec around the sun, by Flynn and others, "On the
/// mass-to-light ratio of the local Galactic disc and the optical luminosity of the Galaxy", 2006.
pub const COLUMN: f64 = 35.5;
/// How many cubic parsecs with as many old stars as around the sun have as many as are above and
/// below a square parsec there.
pub const SUN_HEIGHT: f64 = 648.0;

/// Most discs do not get thinner at the same rate everywhere: from some distance on, they do so faster,
/// or slower.
#[derive(Clone, Copy, Debug)]
pub struct Bend {
    /// Parsecs from the middle.
    pub from: f64,
    /// How many times as fast they get thinner beyond it.
    pub rate: f64,
}
impl Bend {
    const NONE: Self = Self {
        from: 0.0,
        rate: 1.0,
    };
    /// By Pohlen and Trujillo, "The structure of galactic disks", 2006, sections 5.1 and 5.2.
    fn any(length: f64, random: &mut Random) -> Self {
        let lot = random.share();
        let [from, slower] = [(); 2].map(|()| random.normal());
        let (from, rate) = if lot < 0.6 {
            (2.5 + 0.6 * from, 2.1 + 0.5 * slower)
        } else if lot < 0.9 {
            (4.9 + 0.6 * from, 0.5)
        } else {
            (5.0, 1.0)
        };
        Self {
            from: from.max(1.3) * length,
            rate: rate.max(0.4),
        }
    }
    /// How much there is, relative to the middle, of what gets e times less with each `length` further
    /// out before the bend. O(1).
    fn at(&self, radius: f64, length: f64) -> f64 {
        let past = radius - self.from;
        let past = 0.5 * (past + past.hypot(0.5 * length));
        (-(radius + (self.rate - 1.0) * past) / length).exp()
    }
}

/// The parts of a galaxy that no gas shapes, which get thinner outwards without any detail: a disc,
/// from the number of old stars above a square parsec in its middle.
#[derive(Clone, Copy, Debug)]
pub struct Disc {
    pub middle: f64,
    /// By how many parsecs further out there are e times fewer.
    pub length: f64,
    pub bend: Bend,
    /// A bar takes in the stars around it. About so far from the middle, they are gone.
    pub hole: f64,
    /// The height of all of its layers, relative to that around the sun.
    pub thickness: f64,
}
impl Disc {
    /// Old stars above and below a square parsec, relative to that around the sun. The hole is as
    /// Freudenreich has found it in our galaxy, "A COBE Model of the Galactic Bar and Disk", 1998.
    /// O(1).
    pub fn at(&self, radius: f64) -> f64 {
        let left = if self.hole > 0.0 {
            1.0 - (-(radius / self.hole).powf(1.7)).exp()
        } else {
            1.0
        };
        self.middle * left * self.bend.at(radius, self.length)
    }
}
/// A ball that is as dense at each distance from the middle as Prugniel and Simien have it, "The
/// fundamental plane of early-type galaxies: non-homology of the spatial structure", 1997, but
/// longer along some axes than along others.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bulge {
    pub density: f64,
    /// Along the bar, across it, and out of the disc.
    pub size: Vector,
    /// With the distance relative to the size, the density falls with this power of it,
    pub cusp: f64,
    /// and by e to so many times another power.
    pub bend: f64,
    pub power: f64,
}
impl Bulge {
    /// Of so many solar masses, half of which are seen within `size`. `sharpness` is the index of
    /// Sersic: 1 for a soft ball, and 4 or more for one with a bright middle. O(1).
    fn new(mass: f64, size: Vector, sharpness: f64) -> Self {
        let cusp = 1.0 - 0.6097 / sharpness + 0.05463 / (sharpness * sharpness);
        let bend = 2.0 * sharpness - 1.0 / 3.0 + 0.009876 / sharpness;
        let mut bulge = Self {
            density: 1.0,
            size,
            cusp,
            bend,
            power: sharpness.recip(),
        };
        // The sum over shells, each a little further out than the one before.
        const STEP: f64 = 0.05;
        let shell = |step: i32| {
            let distance = (STEP * f64::from(step)).exp();
            4.0 * PI * distance.powi(3) * STEP * bulge.at(distance)
        };
        let sum: f64 = (-200..160).map(shell).sum();
        bulge.density = mass / (sum * size.iter().product::<f64>() * COLUMN / SUN_HEIGHT);
        bulge
    }
    /// The density at a distance that is relative to the size. O(1).
    pub fn at(&self, distance: f64) -> f64 {
        let distance = distance.max(Self::NEAREST);
        self.density * (-self.cusp * distance.ln() - self.bend * distance.powf(self.power)).exp()
    }
    /// Within that, it is not denser any more.
    pub const NEAREST: f64 = 1e-3;
}
/// A long and flat bar through the middle.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bar {
    pub density: f64,
    /// By how much further along it, across it, and upwards there are e times fewer stars.
    pub size: Vector,
    /// Where it ends.
    pub end: [f64; 2],
}
impl Bar {
    const NONE: Self = Self {
        density: 0.0,
        size: [1.0; 3],
        end: [0.0, 1.0],
    };
    /// For how far a place is along it, across it, and upwards. It never grows with any of them. O(1).
    pub fn at(&self, [along, across, height]: Vector) -> f64 {
        let end = smoothstep([self.end[1], self.end[0]], along);
        let beside = across / self.size[1];
        self.density * end * (-along / self.size[0] - beside * beside - height / self.size[2]).exp()
    }
}
/// Old stars far around everything, on flat balls. With each doubling of the distance, there are
/// seven times fewer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Halo {
    pub density: f64,
    pub size: f64,
}
impl Halo {
    const POWER: f64 = 2.8;
    pub const FLATNESS: f64 = 0.6;
    /// O(1).
    pub fn at(&self, [radius, height]: [f64; 2]) -> f64 {
        let distance = length([radius, height / Self::FLATNESS, self.size]) / self.size;
        self.density * distance.powf(-Self::POWER)
    }
}

/// Solar masses of gas above a square parsec: by how many parsecs further out there are e times
/// fewer, and within how many there are next to none.
#[derive(Clone, Copy, Debug)]
pub struct Gas {
    pub middle: f64,
    pub length: f64,
    pub bend: Bend,
    pub hole: f64,
}
impl Gas {
    const NONE: Self = Self {
        middle: 0.0,
        length: 1.0,
        bend: Bend::NONE,
        hole: 0.0,
    };
    /// So much of it in all. O(1).
    fn new(mass: f64, length: f64, bend: Bend, hole: f64) -> Self {
        let gas = |middle| Self {
            middle,
            length,
            bend,
            hole,
        };
        gas(mass / over_disc(length, |radius| gas(1.0).at(radius)))
    }
    /// O(1).
    pub fn at(&self, radius: f64) -> f64 {
        self.middle * (-self.hole / radius).exp() * self.bend.at(radius, self.length)
    }
}
/// The sum of something over a disc that gets e times less for each `length`. O(1).
fn over_disc(length: f64, at: impl Fn(f64) -> f64) -> f64 {
    const STEPS: usize = 200;
    let step = 12.0 * length / STEPS as f64;
    let ring = |index: usize| (index as f64 + 0.5) * step;
    (0..STEPS)
        .map(|index| 2.0 * PI * ring(index) * step * at(ring(index)))
        .sum()
}
/// Solar masses of gas that become stars above a square parsec in a million years.
#[derive(Clone, Copy, Debug)]
pub struct Births {
    pub middle: f64,
    pub length: f64,
    pub bend: Bend,
    /// Within that, there are no more of them.
    pub most: f64,
    /// Closer to the middle, they come to an end.
    pub ends: [f64; 2],
    /// Those in the very middle, relative to around the sun, and how far that reaches.
    pub core: [f64; 2],
}
impl Births {
    /// O(1).
    pub fn at(&self, radius: f64) -> f64 {
        let outwards = self.bend.at(radius.max(self.most), self.length);
        self.middle * outwards * smoothstep(self.ends, radius)
    }
}

/// An arm of the disc.
#[derive(Clone, Debug)]
pub struct Arm {
    /// Places that it leads through, from the outermost one: turns in degrees, and parsecs from the
    /// middle.
    pub places: Vec<[f64; 2]>,
    /// How much of the gas that gathers does so in this one, compared with the others.
    pub strength: f64,
}
/// How everything goes around the middle.
#[derive(Clone, Copy, Debug, Default)]
pub struct Turning {
    /// Parsecs in a million years, far from the middle.
    pub speed: f64,
    /// Closer to the middle than that, everything is slower.
    pub rise: f64,
    /// By how much the arms and the bar turn in a million years, as an angle.
    pub arms: f64,
}
impl Turning {
    /// By how much what goes around in a circle turns in a million years. O(1).
    pub fn at(&self, radius: f64) -> f64 {
        self.speed / radius.hypot(self.rise)
    }
    /// How fast what is beside its circle swings around that. O(1).
    pub fn swing(&self, radius: f64) -> f64 {
        let slower = radius * radius / (radius * radius + self.rise * self.rise);
        self.at(radius) * (4.0 - 2.0 * slower).sqrt()
    }
}
/// How the disc bends out of its plane: up on one side and down on the other.
#[derive(Clone, Copy, Debug)]
pub struct Warp {
    /// How high it is, and that far from the middle.
    pub height: f64,
    pub at: f64,
    /// Where it begins.
    pub from: f64,
    /// The turn at which it is flat.
    pub node: f64,
}
impl Warp {
    const NONE: Self = Self {
        height: 0.0,
        at: 2.0,
        from: 1.0,
        node: 0.0,
    };
    const POWER: f64 = 1.33;
    /// O(1).
    pub fn height(&self, radius: f64, turn: f64) -> f64 {
        let share = ((radius - self.from) / (self.at - self.from)).clamp(0.0, 1.0);
        self.height * share.powf(Self::POWER) * (turn - self.node).sin()
    }
    /// By how much it rises at most for each parsec to any side.
    pub fn steepest(&self) -> f64 {
        self.height.abs() * (Self::POWER / (self.at - self.from) + self.from.recip())
    }
}

/// All numbers that a galaxy follows from.
#[derive(Clone, Debug)]
pub struct Build {
    /// For what is left to chance.
    pub seed: u64,
    /// Solar masses of stars.
    pub stars: f64,
    pub disc: Disc,
    pub bulge: Bulge,
    pub bar: Bar,
    /// By how many radians the bar is turned.
    pub bar_turn: f64,
    pub halo: Halo,
    pub atomic: Gas,
    pub molecular: Gas,
    pub births: Births,
    /// How much dust its gas has, relative to that around the sun.
    pub metals: f64,
    /// How much hotter old stars are than those around the sun: those with fewer metals are.
    pub warmth: f64,
    pub turning: Turning,
    pub arms: Vec<Arm>,
    /// How many times as many old stars there are in arms as between them.
    pub contrast: f64,
    /// The share of clouds and stars that come to be anywhere, not in an arm.
    pub apart: f64,
    /// How many more stars than the mean there are on one side of the middle, two lengths of the disc
    /// from it, and the turn of that side.
    pub lopsided: [f64; 2],
    /// Closer to the middle than that, gas does not go around it in arms.
    pub swept: [f64; 2],
    pub warp: Warp,
    /// In its very middle.
    pub hole: Option<Hole>,
}

/// Parsecs in a million years for each kilometre per second.
const SPEED: f64 = 1.022_7;

/// What decides how bright and how large a galaxy is, beside its kind and its mass.
#[derive(Clone, Copy, Debug)]
pub struct Traits {
    /// From 0 for a disc without arms and 1 for a spiral with a large bulge and tight arms to 8 for one
    /// with neither, and 9 for a disc without any order. Heavier spirals have lower numbers.
    stage: f64,
    /// Solar masses that become stars in a million years, and by how many powers of ten that is more
    /// than usual.
    pub births: f64,
    unusual: f64,
    /// How much hotter old stars are than those around the sun: those with fewer metals are.
    pub warmth: f64,
    /// Within how many parsecs from the middle half of the light is.
    pub half: f64,
}
impl Traits {
    /// For so many solar masses of stars. O(1).
    pub fn new(kind: Kind, stars: f64, seed: u64) -> Self {
        let mut random = Random::new(&[seed, 1]);
        let random = &mut random;
        let log = stars.log10();
        let stage = match kind {
            Kind::Elliptical | Kind::Lenticular => 0.0,
            Kind::Spiral => (4.5 - 2.0 * (log - 10.3) + 1.3 * random.normal()).clamp(1.0, 8.0),
            Kind::Irregular | Kind::Compact => 9.0,
        };
        let unusual = match kind {
            Kind::Elliptical => f64::NEG_INFINITY,
            Kind::Lenticular => -1.4 + 0.4 * random.normal(),
            Kind::Spiral => 0.06 * (stage - 4.0) + 0.2 * random.normal(),
            Kind::Irregular => 0.05 + 0.3 * random.normal(),
            Kind::Compact => 0.9 + 0.2 * random.normal(),
        };
        // Rounds of iron relative to the sun, by Kirby and others, "The Universal Stellar
        // Mass-Stellar Metallicity Relation for Dwarf Galaxies", 2013.
        let iron = (-1.69 + 0.30 * (log - 6.0) + 0.17 * random.normal()).min(0.1);
        // By Lange and others, "Galaxy And Mass Assembly (GAMA): mass-size relations of z<0.1 galaxies
        // subdivided by Sersic index, colour and morphology", 2015, tables B2 and 3.
        let half = match kind {
            Kind::Elliptical => 120.0 * stars.powf(0.11) * (1.0 + stars / 2.25e10).powf(0.67),
            Kind::Lenticular => 30.0 * stars.powf(0.20),
            Kind::Spiral | Kind::Irregular => 40.2 * stars.powf(0.20),
            Kind::Compact => 300.0 * (stars / 1e8).powf(0.25),
        };
        Self {
            stage,
            births: 1e6 * Self::usual(log) * 10f64.powf(unusual.min(Self::most(log))),
            unusual,
            warmth: 10f64.powf(-0.035 * iron),
            half: half * 10f64.powf(0.11 * random.normal()),
        }
    }
    /// By how many powers of ten that is more than usual at most. Only small galaxies form nearly all of
    /// their stars at once.
    fn most(log: f64) -> f64 {
        if log < 10.0 { 1.3 } else { 0.6 }
    }
    /// Solar masses that usually become stars in a year, from the power of ten of the mass of all
    /// stars. By Saintonge and others, "Molecular and atomic gas along and across the main sequence of
    /// star-forming galaxies", 2016, equation 5, for heavy galaxies, and by McGaugh, Schombert, and
    /// Lelli, "The Star Forming Main Sequence of Dwarf Low Surface Brightness Galaxies", 2017,
    /// equation 5, for light ones. O(1).
    fn usual(log: f64) -> f64 {
        10f64.powf(if log > 10.0 {
            -2.332 * log + 0.4156 * log * log - 0.01828 * log.powi(3)
        } else {
            log - 10.11
        })
    }
    /// The most that a galaxy with so many solar masses of stars forms in a million years. O(1).
    pub fn most_births(stars: f64) -> f64 {
        let log = stars.log10();
        1e6 * Self::usual(log) * 10f64.powf(Self::most(log))
    }
}

impl Build {
    /// Of some kind, with so many solar masses of stars. The seed decides everything that is left to
    /// chance. O(1).
    pub fn new(kind: Kind, stars: f64, seed: u64) -> Self {
        let mut random = Random::new(&[seed, 2]);
        let random = &mut random;
        let traits = Traits::new(kind, stars, seed);
        let mut build = Self {
            seed,
            stars,
            disc: Disc {
                middle: 0.0,
                length: 1000.0,
                bend: Bend::NONE,
                hole: 0.0,
                thickness: 1.0,
            },
            bulge: Bulge {
                size: [1.0; 3],
                power: 1.0,
                ..Bulge::default()
            },
            bar: Bar::NONE,
            bar_turn: 2.0 * PI * random.share(),
            halo: Halo {
                density: 0.0,
                size: 1000.0,
            },
            atomic: Gas::NONE,
            molecular: Gas::NONE,
            births: Births {
                middle: 0.0,
                length: 1.0,
                bend: Bend::NONE,
                most: 0.0,
                ends: [-1.0, 0.0],
                core: [0.0, 1.0],
            },
            metals: 0.0,
            warmth: traits.warmth,
            turning: Turning::default(),
            arms: Vec::new(),
            contrast: 1.0,
            apart: 1.0,
            // By Zaritsky and others, "On the Origin of Lopsidedness in Galaxies as Determined from
            // the Spitzer Survey of Stellar Structure in Galaxies", 2013, figures 5 and 10.
            lopsided: [
                (0.08 + 0.02 * traits.stage) * (1.0 + 0.5 * random.normal()).clamp(0.2, 2.0),
                2.0 * PI * random.share(),
            ],
            swept: [0.0, 1.0],
            warp: Warp::NONE,
            hole: None,
        };
        if kind == Kind::Elliptical {
            build.hole = Hole::of(stars, seed);
            build.bulge = elliptical(stars, traits.half, random);
            build.halo = halo(0.05 * stars, 3.0 * build.bulge.size[0]);
        } else {
            build.fill(kind, traits, random);
        }
        build
    }

    /// Everything that a galaxy with a disc has.
    fn fill(&mut self, kind: Kind, traits: Traits, random: &mut Random) {
        let Traits { stage, unusual, .. } = traits;
        let stars = self.stars;
        // Many of the relations are between powers of ten.
        let log = stars.log10();
        // How much of the light the bulge gives, by Graham and Worley, "Inclination- and
        // dust-corrected galaxy parameters: bulge-to-disc ratios and size-luminosity relations",
        // 2008, table 4.
        let bulge = if stage > 8.5 {
            0.0
        } else {
            let relative = 10f64.powf(-0.25 - 0.16 * stage + 0.3 * random.normal());
            (relative / (1.0 + relative)).min(0.6)
        };
        // For a disc alone, that is 1,68 lengths.
        let length = traits.half / (1.68 - 1.7 * bulge);

        // By Erwin, "The Dependence of Bar Frequency on Galaxy Mass, Colour, and Gas Content",
        // 2018, equation 6 and the fit to the lengths of all bars.
        let often = 1.0 / (1.0 + (82.2 - 17.1 * log + 0.88 * log * log).exp());
        let bar = (kind != Kind::Compact && random.share() < often).then(|| {
            let bend = 10.24;
            let line = -1.17 + 0.15 * log.min(bend) + 0.44 * (log - bend).max(0.0);
            (1000.0 * 10f64.powf(line + 0.15 * random.normal())).min(2.2 * length)
        });

        // By Kregel, van der Kruit, and de Grijs, "Flattening and truncation of stellar discs in
        // edge-on spiral galaxies", 2002: 7,3 with a deviation of 2,2. Small ones are thicker.
        let flatness = match kind {
            Kind::Irregular => 4.0 + 0.7 * random.normal(),
            Kind::Compact => 2.5,
            _ => (7.6 + 1.6 * random.normal()).max(4.5),
        };
        let bend = Bend::any(length, &mut Random::new(&[self.seed, 3]));
        let disc = |middle| Disc {
            middle,
            length,
            bend,
            // As it is in our galaxy.
            hole: 0.57 * bar.unwrap_or(0.0),
            thickness: length / flatness / 300.0,
        };
        // A bar has the stars that are not beside it any more.
        let left = over_disc(length, |radius| disc(1.0).at(radius));
        let in_bar = (1.0 - bulge) * (1.0 - left / (2.0 * PI * length * length));
        self.disc = disc(stars * (1.0 - bulge - in_bar) / left / COLUMN);
        self.hole = Hole::of(bulge * stars, self.seed);
        if bulge > 0.0 {
            // By Graham and Worley as well.
            let size = 0.22 * length * 10f64.powf(0.2 * random.normal());
            let sharpness = (2.8 - 0.2 * stage + 0.6 * random.normal()).clamp(0.8, 4.0);
            let size = [1.05 * size, 0.95 * size, (0.85 - 0.03 * stage) * size];
            self.bulge = Bulge::new(bulge * stars, size, sharpness);
        }
        if let Some(reach) = bar {
            let size = [
                0.55 * reach,
                0.22 * reach,
                0.6 * 300.0 * self.disc.thickness,
            ];
            let end = [0.8 * reach, 1.1 * reach];
            // Of the space that is as full as its middle: how much of it is along its length, and
            // that of a bell across it.
            let along = 2.0 * size[0] * (1.0 - (-0.95 * reach / size[0]).exp());
            let space = along * PI.sqrt() * size[1] * 2.0 * size[2];
            self.bar = Bar {
                density: in_bar * stars / (space * COLUMN / SUN_HEIGHT),
                size,
                end,
            };
        }
        self.halo = halo(0.01 * stars, length);

        // By Scholte and others, "The atomic gas sequence and mass-metallicity relation from dwarfs
        // to massive galaxies", 2024, table 1, for all galaxies, and by Catinella and others,
        // "xGASS: Total cold gas scaling relations and molecular-to-atomic gas ratios of galaxies in
        // the local Universe", 2018, table 3.
        let atomic = 0.45
            - 0.14 * (log - 7.0)
            - 0.714 / 1.2 * (1.0 + 10f64.powf(1.2 * (log - 8.98))).log10();
        let atomic = stars * 10f64.powf(atomic + 0.6 * unusual.clamp(-1.6, 0.6));
        // Small ones that form many stars use it up.
        let left = if kind == Kind::Compact { 0.3 } else { 1.0 };
        let molecular = left * atomic * 10f64.powf(-0.85 + 0.15 * (log - 9.5));
        // How far the gas reaches, by Wang and others, "New Lessons from the HI Size-Mass Relation
        // of Galaxies", 2016: there, one solar mass of it is above a square parsec.
        let edge = 500.0 * 10f64.powf(0.506 * atomic.log10() - 3.293);
        let hole = bar.map_or(0.1 * length, |reach| 0.8 * reach);
        self.atomic = {
            let gas = |length| Gas::new(atomic, length, Bend::NONE, hole);
            let (mut short, mut long) = (0.1 * edge, 2.0 * edge);
            for _ in 0..20 {
                let middle = 0.5 * (short + long);
                if gas(middle).at(edge) < 1.0 {
                    short = middle;
                } else {
                    long = middle;
                }
            }
            gas(short)
        };
        // Clouds and young stars get fewer outwards as the disc does, by Leroy and others, "The Star
        // Formation Efficiency in Nearby Galaxies", 2008.
        self.molecular = Gas::new(molecular, length, bend, hole);
        let mut newborn = Births {
            middle: 1.0,
            length,
            bend,
            most: bar.unwrap_or(0.0),
            ends: bar.map_or([-1.0, 0.0], |reach| [0.5 * reach, 0.85 * reach]),
            core: [
                bar.map_or(0.0, |_| 60.0 * 10f64.powf(unusual + 0.3 * random.normal())),
                0.03 * bar.unwrap_or(length),
            ],
        };
        newborn.middle = traits.births / over_disc(length, |radius| newborn.at(radius));
        self.births = newborn;
        // By Scholte and others as well, relative to a galaxy like ours.
        let metals = |log: f64| -0.2439 / 1.2 * (1.0 + 10f64.powf(-1.2 * (log - 10.49))).log10();
        self.metals = 10f64.powf(metals(log) - metals(10.74));

        // By Lelli, McGaugh, and Schombert, "The Small Scatter of the Baryonic Tully-Fisher
        // Relation", 2016.
        let baryons = stars + 1.33 * atomic + molecular;
        let speed = 10f64.powf((baryons.log10() - 2.27) / 3.71) * SPEED;
        let rise = match kind {
            // Without a middle that is heavier than the rest, everything goes around together.
            Kind::Irregular | Kind::Compact => 1.6 * length,
            _ => length * (0.25 + 0.9 * smoothstep([10.2, 8.2], log)),
        };
        self.turning = Turning {
            speed,
            rise,
            arms: 0.0,
        };
        // Bars end shortly before the place where the disc goes around as fast as they do.
        let together = bar.map_or(2.6 * length, |reach| 1.25 * reach);
        self.turning.arms = self.turning.at(together);
        self.swept = bar.map_or([0.02 * length, 0.2 * length], |reach| {
            [0.35 * reach, 0.85 * reach]
        });
        if kind == Kind::Spiral {
            self.grow_arms(stage, bar, random);
        }
        // About half of all discs are bent.
        if random.share() < 0.5 {
            self.warp = Warp {
                height: 0.35 * length * random.normal(),
                at: 7.0 * length,
                from: 3.0 * length,
                node: 0.0,
            };
        }
    }

    /// By Diaz-Garcia and others, "The shapes of spiral arms in the S4G survey and their connection
    /// with stellar bars", 2019, figure 8 and table 2.
    fn grow_arms(&mut self, stage: f64, bar: Option<f64>, random: &mut Random) {
        let length = self.disc.length;
        let lot = random.share();
        let grand = 0.55 - 0.08 * stage;
        let many = 0.42;
        let steepness = (13.0 + 0.9 * stage + 3.5 * random.normal()).clamp(7.0, 32.0);
        let slope = steepness.to_radians().tan().recip().to_degrees();
        // By how much brighter old stars are in arms, in magnitudes: Elmegreen and others, "Grand
        // Design and Flocculent Spirals in the Spitzer Survey of Stellar Structure in Galaxies",
        // 2011, section 4 and, without any order, table 3.
        let mut contrast = |usual: f64, spread: f64| {
            let brighter = usual + spread * random.normal();
            10f64.powf(0.4 * brighter.max(0.2))
        };
        if lot > grand + many {
            // Without any order, there are only short pieces of arms.
            self.apart = 0.3;
            self.contrast = contrast(0.34, 0.18);
            for _ in 0..24 {
                let middle = length * (0.5 + 3.5 * random.share());
                let turn = 360.0 * random.share();
                let half = 0.12 + 0.12 * random.share();
                self.arms.push(Arm {
                    places: [1.0, 0.0, -1.0]
                        .map(|end| [turn - slope * half * end, middle * (half * end).exp()])
                        .to_vec(),
                    strength: 0.5 + 0.5 * random.share(),
                });
            }
            return;
        }
        let count = if lot < grand {
            self.contrast = contrast(1.14, 0.44);
            2
        } else {
            self.contrast = contrast(0.81, 0.28);
            3 + (3.0 * random.share()) as usize
        };
        // About as much gas is between arms as in them: Querejeta and others, "Stellar structures,
        // molecular gas, and star formation across the PHANGS sample of nearby galaxies", 2021.
        self.apart = if count == 2 { 0.25 } else { 0.4 };
        let from = bar.unwrap_or(0.7 * length);
        for arm in 0..count {
            let begin = self.bar_turn.to_degrees()
                + 360.0 * arm as f64 / count as f64
                + if count > 2 {
                    25.0 * random.normal()
                } else {
                    0.0
                };
            let from = from * (1.0 + if arm > 1 { 0.6 * random.share() } else { 0.0 });
            let to = length * (4.6 + 0.8 * random.normal()).max(3.0);
            const KNOTS: usize = 6;
            // No arm is as steep everywhere.
            let mut turn = begin;
            let mut places = Vec::new();
            for knot in 0..KNOTS {
                let radius = from * (to / from).powf(knot as f64 / (KNOTS - 1) as f64);
                places.push([turn, radius]);
                let part = (to / from).ln() / (KNOTS - 1) as f64;
                turn -= slope * part * (1.0 + 0.25 * random.normal()).max(0.4);
            }
            places.reverse();
            self.arms.push(Arm {
                places,
                strength: if arm < 2 {
                    1.0
                } else {
                    0.6 + 0.4 * random.share()
                },
            });
        }
    }

    /// Nothing that can be seen of it is more parsecs away from its middle.
    pub fn bounds(&self) -> f64 {
        let round = 20.0 * self.bulge.size[0];
        if self.has_disc() {
            round.max(9.0 * self.disc.length)
        } else {
            round
        }
    }
    /// On maps of the disc, no place is as far from the middle as that.
    pub fn reach(&self) -> f64 {
        7.7 * self.disc.length
    }
    /// The height of all layers of the disc at some distance from the middle, relative to that around
    /// the sun. Far out, they get thicker. O(1).
    pub fn thickness(&self, radius: f64) -> f64 {
        let lengths = radius / self.disc.length;
        self.disc.thickness * ((lengths - 3.5) / 3.8).max(0.0).exp()
    }
    /// How far a place is along the bar, across it, and upwards.
    pub fn beside_bar(&self, [x, y, z]: Vector) -> Vector {
        let (sine, cosine) = self.bar_turn.sin_cos();
        [x * cosine - y * sine, x * sine + y * cosine, z]
    }
    /// The other way around.
    pub fn away_from_bar(&self, [along, across, up]: Vector) -> Vector {
        let (sine, cosine) = self.bar_turn.sin_cos();
        [
            along * cosine + across * sine,
            across * cosine - along * sine,
            up,
        ]
    }
    /// All old stars that are not in the disc. O(1).
    pub fn round(&self, place: Vector) -> f64 {
        let beside = self.beside_bar(place).map(f64::abs);
        let around = [place[0].hypot(place[1]), place[2].abs()];
        let relative = [0, 1, 2].map(|axis| beside[axis] / self.bulge.size[axis]);
        self.bulge.at(length(relative)) + self.bar.at(beside) + self.halo.at(around)
    }
    /// How many more stars there are on one side of the middle, relative to the mean. O(1).
    pub fn one_side(&self, radius: f64) -> f64 {
        const MOST: f64 = 0.7;
        (self.lopsided[0] * radius / (2.0 * self.disc.length)).min(MOST)
    }
    /// The turn of that side, which trails behind further out. O(1).
    pub fn side(&self, radius: f64) -> f64 {
        self.lopsided[1] - 0.25 * radius / self.disc.length
    }
    /// The share of the gas at some distance from the middle that goes around it as arms expect. Closer
    /// in, a bar sweeps it away. O(1).
    pub fn in_arms(&self, radius: f64) -> f64 {
        smoothstep(self.swept, radius)
    }
    /// Solar masses that become stars in a million years, and those of molecular gas. O(1).
    pub fn births_and_gas(&self) -> [f64; 2] {
        [
            over_disc(self.births.length, |radius| self.births.at(radius)),
            over_disc(self.molecular.length, |radius| self.molecular.at(radius)),
        ]
    }
    /// Whether it has more than its old stars.
    pub fn has_gas(&self) -> bool {
        self.atomic.middle > 0.0
    }
    /// Whether it has a disc.
    pub fn has_disc(&self) -> bool {
        self.disc.middle > 0.0
    }
}

/// O(1).
fn elliptical(stars: f64, half: f64, random: &mut Random) -> Bulge {
    let log = stars.log10();
    // By Graham and Guzman, "HST Photometry of Dwarf Elliptical Galaxies in Coma", 2003: the
    // sharpness follows from the light, which is that of old stars.
    let blue = 5.45 - 2.5 * (log - 0.65);
    let sharpness = 10f64.powf(-(blue + 14.3) / 9.4 + 0.08 * random.normal());
    let sharpness = sharpness.clamp(0.6, 8.0);
    // By Padilla and Strauss, "The shapes of galaxies in the Sloan Digital Sky Survey", 2008, table
    // 2: heavy ones are rounder.
    let height = 0.41 + 0.35 * smoothstep([9.0, 11.2], log);
    let height = (height + 0.17 * random.normal()).clamp(0.25, 1.0);
    let width = 1.0 - (-2.4 + 0.9 * random.normal()).exp().min(0.4);
    let mean = (width * height * width).cbrt();
    Bulge::new(
        stars,
        [1.0, width, height * width].map(|axis| axis / mean * half),
        sharpness,
    )
}
/// So many solar masses around a galaxy of some size. O(1).
fn halo(stars: f64, size: f64) -> Halo {
    // The sum of its formula out to 30 sizes is that of so many cubes with its size as an edge.
    const SPACE: f64 = 4.0 * PI * 0.6 * 4.1;
    Halo {
        density: stars / (SPACE * size.powi(3) * COLUMN / SUN_HEIGHT),
        size,
    }
}
