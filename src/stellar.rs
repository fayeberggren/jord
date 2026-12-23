//! What kinds of stars there are: how many of each brightness, how hot they are, and which colour
//! that gives them.

use crate::random::Random;
use std::f64::consts::LN_10;

/// The absolute magnitude of a star with the sun's power, and its temperature in kelvins.
pub const SUN_MAGNITUDE: f64 = 4.83;
pub const SUN_TEMPERATURE: f64 = 5772.0;
/// In metres.
pub const SUN_RADIUS: f64 = 6.957e8;

/// Stars that are spread through the galaxy in the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Population {
    /// Stars of all ages, which have left the places where they were born long ago.
    Old,
    /// Bright stars, which live too short for that: they are still in the arms and close to the
    /// middle of the disc.
    Young,
}
impl Population {
    pub const ALL: [Self; 2] = [Self::Old, Self::Young];
}

/// Stars in 10.000 cubic parsecs around the sun, for absolute magnitudes from -6 on, each up to
/// half a magnitude brighter or fainter. From LeDrew, "The Real Starry Sky", 2001, table 1.
const LUMINOSITIES: [f64; 21] = [
    1e-4, 6e-4, 0.0029, 0.013, 0.05, 0.25, 1.0, 3.0, 5.0, 12.0, 17.0, 29.0, 30.0, 32.0, 33.0, 42.0,
    70.0, 90.0, 127.0, 102.0, 102.0,
];
/// The brightest absolute magnitude there.
pub const BRIGHTEST: f64 = -6.5;

/// Dwarfs, which are most stars: the absolute magnitude, the temperature in kelvins, and by how
/// many magnitudes all of the light together is brighter than the part of it that can be seen. From
/// Mamajek, "A Modern Mean Dwarf Stellar Color and Effective Temperature Sequence", 2022, at
/// <https://www.pas.rochester.edu/~emamajek/EEM_dwarf_UBVIJHK_colors_Teff.txt>.
const DWARFS: [[f64; 3]; 21] = [
    [-5.8, 44_900.0, -4.01],
    [-4.5, 35_100.0, -3.24],
    [-3.9, 31_400.0, -2.99],
    [-2.6, 24_500.0, -2.44],
    [-1.8, 20_600.0, -2.03],
    [-1.2, 17_000.0, -1.54],
    [-0.55, 14_500.0, -1.13],
    [0.5, 10_700.0, -0.42],
    [1.16, 9300.0, -0.14],
    [1.94, 8250.0, -0.02],
    [2.57, 7220.0, 0.01],
    [3.69, 6350.0, -0.03],
    [SUN_MAGNITUDE, SUN_TEMPERATURE, -0.09],
    [5.78, 5270.0, -0.195],
    [6.5, 4830.0, -0.375],
    [7.64, 4300.0, -0.75],
    [8.56, 3930.0, -1.07],
    [9.64, 3660.0, -1.42],
    [10.61, 3470.0, -1.78],
    [12.61, 3210.0, -2.51],
    [15.3, 2930.0, -3.58],
];
/// The same for giants, but for the light that cannot be seen.
const GIANTS: [[f64; 2]; 8] = [
    [-3.0, 3400.0],
    [-2.0, 3650.0],
    [-1.0, 4000.0],
    [0.0, 4350.0],
    [1.0, 4750.0],
    [2.0, 4900.0],
    [3.0, 5000.0],
    [3.7, 5400.0],
];
/// And for white dwarfs, all of which are about as large as Earth.
const WHITE_DWARFS: [[f64; 2]; 5] = [
    [10.0, 25_000.0],
    [11.0, 15_500.0],
    [12.0, 10_500.0],
    [13.0, 7700.0],
    [14.0, 6000.0],
];
/// How many of the stars of a magnitude are no dwarfs any more, but giants or supergiants. About
/// half of the bright ones are, after Bahcall and Soneira, "The universe at faint magnitudes", 1980.
const GROWN: [[f64; 2]; 6] = [
    [-6.0, 0.56],
    [-1.0, 0.5],
    [0.0, 0.45],
    [1.0, 0.39],
    [2.0, 0.29],
    [3.7, 0.0],
];
/// How many of those are young: supergiants.
const SUPERGIANTS: [[f64; 2]; 2] = [[-4.0, 1.0], [-1.0, 0.0]];
/// How many of all stars are white dwarfs.
const WHITE: [[f64; 2]; 4] = [[9.5, 0.0], [10.0, 0.01], [12.0, 0.04], [14.0, 0.09]];

/// Between the entries of a table, by their first numbers. O(entries).
fn between<const N: usize>(table: &[[f64; N]], x: f64, column: usize) -> f64 {
    let next = table.partition_point(|entry| entry[0] < x);
    let (Some(after), Some(before)) = (table.get(next), table.get(next.wrapping_sub(1))) else {
        return table[next.min(table.len() - 1)][column];
    };
    let share = (x - before[0]) / (after[0] - before[0]);
    before[column] + (after[column] - before[column]) * share
}

/// How many of the dwarfs of a magnitude are young. The discs of faint dwarfs are 325 parsecs high,
/// and those of brighter ones as Bahcall and Soneira have it: 82,5 parsecs less for each magnitude,
/// down to 90. A mix of a high disc and a low one gives any height between them.
fn young_dwarfs(magnitude: f64) -> f64 {
    let height = (82.5 * magnitude - 97.5).clamp(90.0, 325.0);
    (325.0 - height) / (325.0 - 90.0)
}
/// How many of the stars of a magnitude belong to a population.
fn share(population: Population, magnitude: f64) -> f64 {
    let grown = between(&GROWN, magnitude, 1);
    let young =
        (1.0 - grown) * young_dwarfs(magnitude) + grown * between(&SUPERGIANTS, magnitude, 1);
    match population {
        Population::Old => 1.0 - young,
        Population::Young => young,
    }
}
/// The parts of a range of magnitudes that lie in different entries of [`LUMINOSITIES`]: from
/// where to where, and stars of a population in a cubic parsec around the sun. O(entries).
pub fn bins(population: Population, [first, last]: [f64; 2]) -> impl Iterator<Item = [f64; 3]> {
    (0..).zip(LUMINOSITIES).filter_map(move |(index, stars)| {
        let brightest = BRIGHTEST + f64::from(index);
        let (from, to) = (first.max(brightest), last.min(brightest + 1.0));
        (from < to).then(|| {
            let stars = stars * share(population, brightest + 0.5);
            [from, to, stars * 1e-4 * (to - from)]
        })
    })
}
/// All magnitudes.
const EVERY: [f64; 2] = [BRIGHTEST, BRIGHTEST + LUMINOSITIES.len() as f64];

/// How many times brighter one magnitude is than another.
pub fn brighter(magnitude: f64, than: f64) -> f64 {
    10f64.powf(0.4 * (than - magnitude))
}

/// The temperature of one of the stars of a population and a magnitude, in kelvins. O(1).
pub fn temperature(population: Population, magnitude: f64, random: &mut Random) -> f64 {
    let grown = between(&GROWN, magnitude, 1);
    let supergiants = between(&SUPERGIANTS, magnitude, 1);
    let (grown, dwarfs) = match population {
        Population::Old => (
            grown * (1.0 - supergiants),
            (1.0 - grown) * (1.0 - young_dwarfs(magnitude)),
        ),
        Population::Young => (grown * supergiants, (1.0 - grown) * young_dwarfs(magnitude)),
    };
    // No two are quite alike.
    let spread = 1.0 + 0.06 * (random.share() - random.share());
    let is_grown = random.share() * (grown + dwarfs) < grown;
    let place = random.share();
    spread
        * match population {
            Population::Young if is_grown && place < 0.5 => 3400.0 + 1200.0 * place,
            Population::Young if is_grown => 8000.0 * 3f64.powf(2.0 * place - 1.0),
            Population::Old if is_grown => between(&GIANTS, magnitude, 1),
            Population::Old if place < between(&WHITE, magnitude, 1) => {
                between(&WHITE_DWARFS, magnitude, 1)
            }
            _ => between(&DWARFS, magnitude, 1),
        }
}
/// The radius of a star in metres, from its absolute magnitude and its temperature. O(1).
pub fn radius(magnitude: f64, temperature: f64) -> f64 {
    let by_temperature = DWARFS.map(|[_, temperature, unseen]| [-temperature, unseen]);
    let whole =
        |magnitude: f64, temperature: f64| magnitude + between(&by_temperature, -temperature, 1);
    let power = brighter(
        whole(magnitude, temperature),
        whole(SUN_MAGNITUDE, SUN_TEMPERATURE),
    );
    SUN_RADIUS * power.sqrt() * (SUN_TEMPERATURE / temperature).powi(2)
}

/// The colour of what glows at a temperature in kelvins, as linear light on an sRGB screen that
/// looks as bright as white does. O(1).
pub fn colour(temperature: f64) -> [f64; 3] {
    /// How the eye sees each wavelength, as sums of bells: the height, the middle in nanometres,
    /// and how steep the sides are. From Wyman, Sloan, and Shirley, "Simple Analytic Approximations
    /// to the CIE XYZ Color Matching Functions", 2013.
    const EYE: [&[[f64; 4]]; 3] = [
        &[
            [0.362, 442.0, 0.0624, 0.0374],
            [1.056, 599.8, 0.0264, 0.0323],
            [-0.065, 501.1, 0.0490, 0.0382],
        ],
        &[
            [0.821, 568.8, 0.0213, 0.0247],
            [0.286, 530.9, 0.0613, 0.0322],
        ],
        &[
            [1.217, 437.0, 0.0845, 0.0278],
            [0.681, 459.0, 0.0385, 0.0725],
        ],
    ];
    const TO_SCREEN: [[f64; 3]; 3] = [
        [3.2406, -1.5372, -0.4986],
        [-0.9689, 1.8758, 0.0415],
        [0.0557, -0.2040, 1.0570],
    ];
    let mut seen = [0.0; 3];
    for step in 0..40 {
        let wavelength = 385.0 + 10.0 * f64::from(step);
        let glow = (wavelength / 550.0).powi(-5)
            / ((1.438_777e7 / (wavelength * temperature)).exp() - 1.0);
        for (seen, bells) in seen.iter_mut().zip(EYE) {
            for [height, middle, left, right] in bells {
                let steepness = if wavelength < *middle { left } else { right };
                let aside = (wavelength - middle) * steepness;
                *seen += glow * height * (-0.5 * aside * aside).exp();
            }
        }
    }
    // The second number is how bright it looks.
    TO_SCREEN.map(|row| {
        let light: f64 = row.iter().zip(seen).map(|(part, seen)| part * seen).sum();
        (light / seen[1]).max(0.0)
    })
}
/// How much of the light that can be seen of something as hot as that is left once its waves are
/// `stretch` times as long. O(1).
pub fn reddened(temperature: f64, stretch: f64) -> f64 {
    surface(temperature / stretch) / surface(temperature)
}
/// How bright a surface looks that glows at a temperature in kelvins, relative to that of the sun. O(1).
pub fn surface(temperature: f64) -> f64 {
    // What the eye sees best is 550 nanometres long.
    let glow = |temperature: f64| ((1.438_777e7 / (550.0 * temperature)).exp() - 1.0).recip();
    glow(temperature) / glow(SUN_TEMPERATURE)
}
/// The brightest part of a colour gives one, so that nothing is brighter than a screen can show.
pub fn screen_colour(temperature: f64) -> [f64; 3] {
    let colour = colour(temperature);
    let most = colour.into_iter().fold(0.0, f64::max);
    colour.map(|part| part / most)
}

/// How bright a colour looks. O(1).
pub fn brightness([red, green, blue]: [f64; 3]) -> f64 {
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// How much light the stars of a population give that stand in one cubic parsec around the sun, seen
/// from one parsec away, relative to a star of magnitude zero: red, green, and blue. Each is `warmth`
/// times as hot as usual, but as bright. O(entries of [`LUMINOSITIES`]).
pub fn light_around_sun(population: Population, warmth: f64) -> [f64; 3] {
    /// Stars of each entry that stand for all of them.
    const SAMPLES: usize = 32;
    let mut random = Random::new(&[population as u64]);
    let mut sum = [0.0; 3];
    for [first, last, stars] in bins(population, EVERY) {
        for sample in 0..SAMPLES {
            let place = (sample as f64 + 0.5) / SAMPLES as f64;
            let magnitude = first + (last - first) * place;
            let light = stars / SAMPLES as f64 * brighter(magnitude, 5.0);
            let colour = colour(warmth * temperature(population, magnitude, &mut random));
            for (sum, part) in sum.iter_mut().zip(colour) {
                *sum += light * part;
            }
        }
    }
    sum
}
/// The absolute magnitude of the star of a population that is brighter than those that give half of
/// all its light. O(entries of [`LUMINOSITIES`]).
pub fn middle_magnitude(population: Population) -> f64 {
    let light = |[first, last, stars]: [f64; 3]| {
        // The mean of all magnitudes between the two.
        let ends = brighter(first, 0.0) - brighter(last, 0.0);
        stars * ends / (0.4 * LN_10 * (last - first))
    };
    let mut left = 0.5 * bins(population, EVERY).map(light).sum::<f64>();
    for bin in bins(population, EVERY) {
        let given = light(bin);
        if left < given {
            let [first, last, _] = bin;
            return first + (last - first) * left / given;
        }
        left -= given;
    }
    EVERY[1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_is_as_large_as_it_is() {
        assert!((radius(SUN_MAGNITUDE, SUN_TEMPERATURE) / SUN_RADIUS - 1.0).abs() < 1e-9);
        // Sirius, Betelgeuse, Barnard's star, and Sirius B: 1,71, about 760, 0,19, and 0,0081.
        for (magnitude, temperature, expected) in [
            (1.45, 9850.0, 1.71),
            (-5.85, 3600.0, 760.0),
            (13.2, 3200.0, 0.19),
            (11.2, 25_000.0, 0.0081),
        ] {
            let found = radius(magnitude, temperature) / SUN_RADIUS;
            assert!(
                (0.6..1.5).contains(&(found / expected)),
                "{magnitude}: {found}"
            );
        }
    }

    #[test]
    fn hot_stars_are_blue_and_cool_ones_red() {
        for temperature in [2500.0, 4000.0, 6000.0, 10_000.0, 40_000.0] {
            assert!((brightness(colour(temperature)) - 1.0).abs() < 0.02);
        }
        // Daylight is white.
        assert!(colour(6500.0).iter().all(|part| (0.9..1.1).contains(part)));
        let [red, _, blue] = colour(3500.0);
        assert!(red > 3.0 * blue);
        let [red, _, blue] = colour(20_000.0);
        assert!(blue > 2.0 * red);
    }

    #[test]
    fn stars_around_the_sun_give_as_much_light_as_in_truth() {
        let [old, young] = Population::ALL.map(|population| {
            brightness(light_around_sun(population, 1.0)) / brighter(SUN_MAGNITUDE - 5.0, 0.0)
        });
        // 0,067 times the sun's light in a cubic parsec, from Flynn and others, "On the
        // mass-to-light ratio of the local Galactic disc", 2006.
        assert!((0.04..0.07).contains(&(old + young)), "{old} {young}");
        // Young stars are few, but give half of it.
        assert!((0.4..0.7).contains(&(young / (old + young))), "{young}");
        let [old, young] = Population::ALL
            .map(|population| bins(population, EVERY).map(|bin| bin[2]).sum::<f64>());
        assert!(young < 0.05 * old);
        let [old, young] = Population::ALL.map(middle_magnitude);
        assert!(
            (1.0..4.0).contains(&old) && (-3.0..1.0).contains(&young),
            "{old} {young}"
        );
    }

    #[test]
    fn every_star_has_a_temperature_and_a_size() {
        let mut random = Random::new(&[3]);
        let mut widest: [f64; 2] = [f64::INFINITY, 0.0];
        for population in Population::ALL {
            for step in 0..20_000 {
                let magnitude = EVERY[0] + 21.0 * f64::from(step % 1000) / 1000.0;
                let temperature = temperature(population, magnitude, &mut random);
                assert!((2500.0..50_000.0).contains(&temperature), "{temperature}");
                let radius = radius(magnitude, temperature) / SUN_RADIUS;
                widest = [widest[0].min(radius), widest[1].max(radius)];
            }
        }
        // From white dwarfs to red supergiants.
        assert!((0.003..0.015).contains(&widest[0]), "{widest:?}");
        assert!((500.0..2500.0).contains(&widest[1]), "{widest:?}");
    }
}
