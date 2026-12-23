//! The black hole in the middle of a galaxy, and the gas that falls into it.
//!
//! Lengths are in radii of the hole, unless something else is said. It does not turn itself.

use crate::{
    random::Random,
    stellar::{self, SUN_RADIUS, brighter, brightness},
    vector::Vector,
};
use std::f64::consts::PI;

/// Metres of radius for each solar mass: from closer than that, not even light gets away.
const RADIUS: f64 = 2953.25;
/// Closer than that, nothing goes around a hole for long.
pub const LAST_ORBIT: f64 = 3.0;
/// The share of the energy of all matter in gas that a disc gives as light before it is gone.
const YIELD: f64 = 0.057;
/// Gas that is cooler than so many kelvins gives no light that can be seen.
const DARK: f64 = 1200.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    /// In solar masses.
    pub mass: f64,
    /// From 0 for the one that gets the most gas of all to 1.
    luck: f64,
    /// Out of its disc, along the axes of the galaxy. Gas from anywhere falls in, so discs do not lie
    /// in that of the galaxy.
    pub axis: Vector,
}
impl Hole {
    /// That of a bulge of so many solar masses. By Kormendy and Ho, "Coevolution (Or Not) of
    /// Supermassive Black Holes and Host Galaxies", 2013, equation 10. O(1).
    pub fn of(bulge: f64, seed: u64) -> Option<Self> {
        let mut random = Self::random(seed);
        let luck = random.share();
        (bulge > 0.0).then(|| Self {
            mass: 0.49e9 * (bulge / 1e11).powf(1.16) * 10f64.powf(0.29 * random.normal()),
            luck,
            axis: random.direction(),
        })
    }
    fn random(seed: u64) -> Random {
        Random::new(&[seed, 5])
    }
    /// In metres.
    pub fn radius(&self) -> f64 {
        RADIUS * self.mass
    }
    /// The gas around it when the universe was so many times smaller. O(1).
    pub fn disc(&self, stretch: f64) -> Option<Disc> {
        let share = feeding(self.luck, stretch);
        // The most light that gas can give before that drives it away is 1,26e31 watts for each
        // solar mass.
        const MOST: f64 = 1.26e31;
        /// By Stefan and Boltzmann, in watts for each square metre.
        const GLOW: f64 = 5.670_374e-8;
        let light = share * MOST * self.mass;
        // By Shakura and Sunyaev, "Black holes in binary systems. Observational appearance", 1973.
        let heat = 3.0 * light / (16.0 * PI * GLOW * YIELD * self.radius().powi(2));
        let heat = heat.powf(0.25);
        // Little gas gets so hot and thin close to the hole that it is dark. The less there is, the
        // further out that begins: Yuan and Narayan, "Hot Accretion Flows Around Black Holes", 2014,
        // section 4.2. In NGC 1097, that is at 225 radii.
        let inner = LAST_ORBIT * (0.01 / share).sqrt().max(1.0);
        let outer = (heat / DARK).powf(4.0 / 3.0);
        (outer > 1.3 * inner).then_some(Disc { heat, inner, outer })
    }
}
/// How much light the gas around the hole of a galaxy gives, relative to the most that it can. Half of
/// all holes give less than four millionths, by Ho, "Radiatively Inefficient Accretion in Nearby
/// Galaxies", 2009, table 2. How many give more, now and when the universe was smaller, is by Aird and
/// others, "PRIMUS: The dependence of AGN accretion on host stellar mass and color", 2012. O(1).
fn feeding(luck: f64, stretch: f64) -> f64 {
    const MIDDLE: f64 = 4e-6;
    let luck = 2.0 * luck / stretch.powf(3.8);
    let share = if luck < 1.0 {
        luck.max(1e-9).powf(-1.0 / 0.65)
    } else {
        10f64.powf(4.0 * (1.0 - luck))
    };
    (MIDDLE * share).min(1.0)
}
/// The same for the galaxy with some seed. O(1).
pub fn feeding_of(seed: u64, stretch: f64) -> f64 {
    feeding(Hole::random(seed).share(), stretch)
}

/// Gas that goes around a hole and slowly falls in, thin and flat, and so hot that it glows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Disc {
    /// Its temperature would be so many kelvins at the hole's radius if it had no end inside.
    pub heat: f64,
    pub inner: f64,
    pub outer: f64,
}
impl Disc {
    /// In kelvins. Match `shaders/hole.glsl`.
    pub fn temperature(&self, radius: f64) -> f64 {
        let left = 1.0 - (LAST_ORBIT / radius).sqrt();
        self.heat * radius.powf(-0.75) * left.max(0.0).powf(0.25)
    }
    /// The hottest that it is.
    pub fn hottest(&self) -> f64 {
        // Without an end inside, that is at 49/36 of the last orbit.
        self.temperature(self.inner.max(LAST_ORBIT * 49.0 / 36.0))
    }
    /// The red, green, and blue light of one side of it, seen from straight above one parsec away,
    /// relative to a star of magnitude zero, and within what radius half of it is. `radius` is that of
    /// the hole in metres. O(rings).
    pub fn light(&self, radius: f64) -> ([f64; 3], f64) {
        const RINGS: u32 = 96;
        let step = (self.outer / self.inner).ln() / f64::from(RINGS);
        let rings = (0..RINGS).map(|ring| {
            let radius = self.inner * (step * (f64::from(ring) + 0.5)).exp();
            let temperature = self.temperature(radius).max(100.0);
            let bright = 2.0 * radius * radius * step * stellar::surface(temperature);
            let colour = stellar::colour(temperature);
            (radius, colour.map(|part| part * bright))
        });
        let mut light = [0.0; 3];
        for (_, part) in rings.clone() {
            light = [0, 1, 2].map(|index| light[index] + part[index]);
        }
        let mut left = 0.5 * brightness(light);
        let half = rings
            .into_iter()
            .find(|(_, part)| {
                left -= brightness(*part);
                left <= 0.0
            })
            .map_or(self.outer, |(radius, _)| radius);
        let sun = brighter(stellar::SUN_MAGNITUDE, 5.0) * (radius / SUN_RADIUS).powi(2);
        (light.map(|part| part * sun), half)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hole(mass: f64) -> Hole {
        Hole {
            mass,
            luck: 0.5,
            axis: [0.0, 1.0, 0.0],
        }
    }

    #[test]
    fn as_many_holes_shine_as_were_counted() {
        let shares: Vec<f64> = (0..100_000).map(|seed| feeding_of(seed, 1.0)).collect();
        let above = |least: f64| shares.iter().filter(|share| **share > least).count() as f64 / 1e5;
        assert!((above(4e-6) - 0.5).abs() < 0.01);
        assert!((0.04..0.08).contains(&above(1e-4)), "{}", above(1e-4));
        assert!((0.002..0.005).contains(&above(1e-2)), "{}", above(1e-2));
        // There were more when the universe was young.
        let then = (0..100_000).filter(|seed| feeding_of(*seed, 3.0) > 0.01);
        assert!(then.count() as f64 / 1e5 > 10.0 * above(1e-2));
    }

    #[test]
    fn a_quasar_is_as_bright_as_a_real_one() {
        // 3C 273 has about 9e8 solar masses, and an absolute magnitude of -26,7.
        let hole = hole(9e8);
        let luck = 0.5 * (0.5f64 / 4e-6).powf(-0.65);
        let disc = Hole { luck, ..hole }.disc(1.0).expect("it glows");
        let (light, half) = disc.light(hole.radius());
        let magnitude = 5.0 - 2.5 * brightness(light).log10();
        assert!((-27.5..-25.0).contains(&magnitude), "{magnitude}");
        assert!((30.0..500.0).contains(&half), "{half}");
        // That gives as much light in all as was asked for.
        let step = 1e-3;
        let all: f64 = (0..12_000)
            .map(|index| 3.0 * (step * (f64::from(index) + 0.5)).exp())
            .map(|radius| 4.0 * PI * radius * radius * step * disc.temperature(radius).powi(4))
            .sum();
        let light = all * 5.670_374e-8 * hole.radius().powi(2);
        // Of matter that falls in from far away as if by Newton's laws, a twelfth would be light.
        let expected = 0.5 * 1.26e31 * hole.mass * (1.0 / 12.0) / YIELD;
        assert!((light / expected - 1.0).abs() < 0.03, "{light} {expected}");
    }
}
