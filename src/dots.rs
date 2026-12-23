//! What is so far away that it is only a dot: stars, and most galaxies.

use crate::{universe::Location, vector::length};

/// One dot, as the shaders read it.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dot {
    /// In units of its [`Dots`] from their origin.
    pub place: [i32; 3],
    /// Its light one unit away, relative to that of a star of magnitude zero, as 1024 times the binary
    /// logarithm in 16 bits, and then what [`Dot::star`] or [`Dot::galaxy`] adds. Zero stands for no
    /// dot.
    pub light: u32,
}
/// A number from 0 to 1 in that many bits.
fn packed(share: f64, bits: u32) -> u32 {
    let most = (1u32 << bits) - 1;
    (share.clamp(0.0, 1.0) * f64::from(most)).round() as u32
}
/// Binary logarithms of how much more red light than green light a galaxy can give at least and at most,
/// and blue light.
const RED: [f64; 2] = [-1.0, 1.0];
const BLUE: [f64; 2] = [-3.0, 1.0];
/// Binary logarithms of the smallest and the largest size of a galaxy, in parsecs.
const SIZES: [f64; 2] = [5.0, 18.0];
impl Dot {
    fn new(place: [i32; 3], light: f64, more: u32) -> Self {
        let light = (1024.0 * light.log2()).round();
        Self {
            place,
            light: light.clamp(1.0, u16::MAX.into()) as u32 | more << 16,
        }
    }
    /// The red, green, and blue part of its light takes up 5, 6, and 5 bits.
    pub fn star(place: [i32; 3], light: f64, [red, green, blue]: [f64; 3]) -> Self {
        let colour = packed(red, 5) | packed(green, 6) << 5 | packed(blue, 5) << 11;
        Self::new(place, light, colour)
    }
    /// `light` is its green part. The logarithms of how much more red and blue light there is take
    /// up 4 bits each, and that of the size 8 bits: within so many parsecs is half of its light.
    pub fn galaxy(place: [i32; 3], [red, green, blue]: [f64; 3], size: f64) -> Self {
        let share = |value: f64, ends: [f64; 2]| (value.log2() - ends[0]) / (ends[1] - ends[0]);
        let more = packed(share(red / green, RED), 4)
            | packed(share(blue / green, BLUE), 4) << 4
            | packed(share(size, SIZES), 8) << 8;
        Self::new(place, green, more)
    }
}

/// Dots of one class around some place.
#[derive(Debug, Default)]
pub struct Dots {
    /// Binary logarithm of steps in a unit.
    unit: u32,
    origin: Location,
    /// Within so many metres from there, it has every dot that can be seen from the origin, or from as
    /// much closer to it as the way between the two is long.
    reach: f64,
    pub list: Vec<Dot>,
}
impl Dots {
    /// The part of the spare space that is left when new ones are made.
    const RENEWAL: f64 = 0.5;

    /// Without any dot yet, for the space around a place within some metres.
    pub fn around(place: Location, unit: u32, reach: f64) -> Self {
        Self {
            unit,
            origin: Location::of_cell(unit, place.cell(unit)),
            reach,
            list: Vec::new(),
        }
    }
    pub fn origin(&self) -> Location {
        self.origin
    }
    /// Metres of a unit.
    pub fn unit(&self) -> f64 {
        2f64.powi(self.unit as i32 - 32)
    }
    /// Where something is in units from the origin.
    pub fn units_to(&self, location: Location) -> [i32; 3] {
        location.units_from(self.origin, self.unit)
    }
    /// A place in units from the origin: whole ones, and the rest.
    pub fn place(&self, location: Location) -> ([i32; 3], [f32; 3]) {
        let whole = self.units_to(location);
        let rest = location.from(self.location(whole));
        (whole, rest.map(|axis| (axis / self.unit()) as f32))
    }
    fn location(&self, place: [i32; 3]) -> Location {
        self.origin.further(self.unit, place.map(i64::from))
    }
    /// Where one of its dots is. O(1).
    pub fn location_of(&self, index: usize) -> Location {
        self.location(self.list[index].place)
    }
    /// Which of them is at some location. O(dots).
    pub fn find(&self, location: Location) -> Option<usize> {
        let place = self.units_to(location);
        let found = self.list.iter().position(|dot| dot.place == place)?;
        (self.location_of(found) == location).then_some(found)
    }
    /// Whether a place is close enough for the whole numbers of ways to its dots.
    pub fn is_usable(&self, place: Location) -> bool {
        const MOST: u32 = 1 << 29;
        let whole = self.units_to(place);
        whole.iter().all(|axis| axis.unsigned_abs() <= MOST)
    }
    /// Whether it is time to make others for a place from which something can be seen that is so many
    /// metres away. They were made to reach `spare` times as far.
    pub fn is_outdated(&self, place: Location, furthest: f64, spare: f64) -> bool {
        let left = self.reach - length(place.from(self.origin)) - furthest;
        let new = (spare - 1.0) * furthest;
        !(Self::RENEWAL * new..2.0 * new).contains(&left)
    }
}

/// How dots of a class are seen by a camera that may be on its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passing {
    /// Metres per second.
    pub speed: f64,
}
/// What the camera passes in no more seconds than the first number is not shown, and what takes
/// longer than the second one gives all of its light.
const PASSING: [f64; 2] = [0.25, 0.5];
impl Passing {
    /// In how many seconds the camera passes what can be seen from so many metres away.
    fn seconds(self, furthest: f64) -> f64 {
        furthest / self.speed
    }
    /// How much of its light that shows.
    pub fn share(self, furthest: f64) -> f64 {
        ((self.seconds(furthest) - PASSING[0]) / (PASSING[1] - PASSING[0])).clamp(0.0, 1.0)
    }
    /// Whether it is, or is about to be, slow enough to be seen.
    pub fn is_slow(self, furthest: f64) -> bool {
        self.seconds(furthest) > 0.7 * PASSING[0]
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_are_of_no_use_too_far_away_on_either_side() {
        let dots = Dots::around(Location::default(), 0, 0.0);
        for (metres, is_usable) in [(0.1, true), (1.0, false), (1e20, false)] {
            for metres in [metres, -metres] {
                let place = Location::default().beside([0.0, metres, 0.0]);
                assert_eq!(dots.is_usable(place), is_usable, "{metres}");
            }
        }
    }

    #[test]
    fn a_dot_keeps_its_light_and_its_colour() {
        let star = Dot::star([1, 2, 3], 4.0, [1.0, 0.0, 1.0]);
        assert_eq!(star.light, 2048 | 31 << 16 | 31 << 27);
        let galaxy = Dot::galaxy([0; 3], [2.0, 1024.0, 2048.0], 32.0);
        assert_eq!(galaxy.light, 10_240 | 15 << 20);
        // One without any light is still there.
        assert_eq!(Dot::star([0; 3], 0.0, [0.0; 3]).light, 1);
    }
}
