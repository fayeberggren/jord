//! Which bodies there are in space, where they are, and how bright.

use crate::{
    population::Random,
    stars::{NEAR, SPREAD, Stars, StarsInView, passing},
    terrain::{DEFAULT_SEED, Terrain},
    vector::{Vector, cross, dot, length, sum, unit},
    view::loading_height,
    world::{EARTH_RADIUS, START, SUN},
};
use std::f64::consts::PI;

/// The distance from Earth to the sun, in metres.
pub const ASTRONOMICAL_UNIT: f64 = 149_597_870_700.0;
/// The sun's light on Earth, of which the magnitude is -26,74, relative to a star of magnitude zero.
pub const SUNLIGHT: f64 = 4.97e10;
/// The most bodies around one star, itself included.
pub const MOST_BODIES: usize = 16;

/// A place in space, in steps of 2^-32 metres from a middle that all of space shares. The numbers
/// reach 45 times as far as the universe that can be observed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location([i128; 3]);
const STEPS: f64 = (1u64 << 32) as f64;
impl Location {
    /// Some metres away from here.
    pub fn beside(self, way: Vector) -> Self {
        Self(std::array::from_fn(|i| {
            self.0[i] + (way[i] * STEPS).round() as i128
        }))
    }
    /// Some units of 2^`unit` steps further along each axis.
    pub fn further(self, unit: u32, way: [i64; 3]) -> Self {
        Self(std::array::from_fn(|i| {
            self.0[i] + (i128::from(way[i]) << unit)
        }))
    }
    /// The cell around it in a lattice of cells that are 2^`shift` steps wide.
    pub fn cell(self, shift: u32) -> [i64; 3] {
        self.0.map(|axis| (axis >> shift) as i64)
    }
    /// The lowest corner of such a cell.
    pub fn of_cell(shift: u32, cell: [i64; 3]) -> Self {
        Self(cell.map(|axis| i128::from(axis) << shift))
    }
    /// The way from another place to this one in whole units of 2^`unit` steps, as far as numbers
    /// of 32 bits reach.
    pub fn units_from(self, other: Self, unit: u32) -> [i32; 3] {
        std::array::from_fn(|i| {
            let units = (self.0[i] - other.0[i]) >> unit;
            units.clamp(i32::MIN.into(), i32::MAX.into()) as i32
        })
    }
    /// The way from another place to this one, in metres.
    pub fn from(self, other: Self) -> Vector {
        std::array::from_fn(|i| (self.0[i] - other.0[i]) as f64 / STEPS)
    }
}

/// A ball of fire.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Star {
    pub location: Location,
    /// In metres.
    pub radius: f64,
    /// How much light it gives, relative to the sun.
    pub power: f64,
}
impl Star {
    /// With a radius that suits its power.
    pub fn new(location: Location, power: f64) -> Self {
        const SUN_RADIUS: f64 = 6.957e8;
        Self {
            location,
            radius: SUN_RADIUS * power.powf(0.22),
            power,
        }
    }
    /// From how many metres away it gives that much light.
    pub fn visibility(&self, light: f64) -> f64 {
        ASTRONOMICAL_UNIT * (SUNLIGHT * self.power / light).sqrt()
    }
    /// Its light on a face that looks at it from some metres away. A star of magnitude zero gives
    /// one unit.
    pub fn light(&self, distance: f64) -> f64 {
        let share = ASTRONOMICAL_UNIT / distance;
        SUNLIGHT * self.power * share * share
    }
}

/// A ball of voxels: a planet, a moon, or an asteroid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub location: Location,
    pub terrain: Terrain,
}
impl Body {
    /// From how far above the ground it is seen in voxels, in metres.
    fn loading_height(&self) -> f64 {
        loading_height(self.terrain)
    }
    fn radius(&self) -> f64 {
        self.terrain.globe().radius
    }
}

/// By how much closer another body or star has to be before a camera is relative to that one, so
/// that it does not go back and forth between two.
pub const LEAD: f64 = 0.9;

/// A star with everything that belongs to it. Nothing in it moves.
#[derive(Clone, Debug, PartialEq)]
pub struct System {
    pub star: Star,
    /// Any two are so far apart that never more than one is seen in voxels, and that the camera is
    /// relative to it by then.
    pub bodies: Vec<Body>,
}
impl System {
    /// Where the game starts: on the first body.
    pub fn home() -> Self {
        let star = Star::new(Location::default(), 1.0);
        // Planets stand around it in one plane, some degrees from the first one.
        let beside = unit(cross(SUN, START));
        let planet = |units: f64, degrees: f64, radius: f64, seed: u32| {
            let (sine, cosine) = degrees.to_radians().sin_cos();
            let way = sum([(-cosine, unit(SUN)), (sine, beside)]);
            Body {
                location: (star.location).beside(way.map(|axis| axis * units * ASTRONOMICAL_UNIT)),
                terrain: Terrain::new(seed, radius),
            }
        };
        let moon = |planet: Body, way: Vector, radius: f64, seed: u32| Body {
            location: planet.location.beside(way),
            terrain: Terrain::new(seed, radius),
        };
        let home = planet(1.0, 0.0, EARTH_RADIUS, DEFAULT_SEED);
        let small = planet(1.52, 25.0, 3.39e6, 5);
        Self {
            star,
            bodies: vec![
                home,
                // In sight from the start: to the north, a little to the right.
                moon(home, [-3.0e7, 1.158e8, -9.1e6], 1.737e6, 1),
                // Two that are nearly too small to walk on.
                moon(home, [5.3e6, 2.0e7, 1.23e7], 2000.0, 2),
                moon(home, [1.8e7, -5.0e6, 6.0e6], 300.0, 3),
                planet(0.72, -70.0, 6.05e6, 4),
                small,
                moon(small, [1.6e7, 1.5e7, -1.4e7], 1.1e4, 6),
                planet(0.39, 130.0, 2.44e6, 7),
                planet(5.2, -40.0, 5.0e6, 8),
                planet(30.1, 160.0, 1.19e6, 9),
            ],
        }
    }

    /// What belongs to a star: always the same for the same one.
    pub fn of(star: Star) -> Self {
        let home = Self::home();
        if star.location == home.star.location {
            return home;
        }
        let [x, y, z] = star.location.cell(32).map(|axis| axis as u64);
        let mut random = Random::new(&[x, y, z]);
        let direction = |random: &mut Random| {
            let height = 2.0 * random.share() - 1.0;
            let (sine, cosine) = (2.0 * PI * random.share()).sin_cos();
            let side = (1.0 - height * height).sqrt();
            [side * cosine, height, side * sine]
        };
        // Planets stand around the star in one plane.
        let normal = direction(&mut random);
        let side = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
            .map(|way| cross(normal, way))
            .into_iter()
            .find(|side| length(*side) > 0.1)
            .map(unit)
            .expect("no direction is parallel to both");
        let body = |random: &mut Random, middle: Location, distance: f64, way, radius| Body {
            location: middle.beside(unit(way).map(|axis: f64| axis * distance)),
            terrain: Terrain::new(random.bits(32) as u32, radius),
        };
        let mut bodies = Vec::new();
        // The first one gets about as much light as those of the sun do, and each further one is
        // about as much further away as they are.
        let mut distance = 0.3 * ASTRONOMICAL_UNIT * star.power.sqrt();
        distance = distance.max(20.0 * star.radius).max(5e9) * (1.0 + random.share());
        for _ in 0..1 + random.bits(3) {
            let (sine, cosine) = (2.0 * PI * random.share()).sin_cos();
            let way = sum([(cosine, side), (sine, cross(normal, side))]);
            // From a third to a bit more than that of Earth.
            let radius = 2e6 * 4f64.powf(random.share());
            let planet = body(&mut random, star.location, distance, way, radius);
            bodies.push(planet);
            let mut height = 5e7;
            for _ in 0..random.bits(2) {
                if bodies.len() == MOST_BODIES - 1 {
                    break;
                }
                height *= 1.0 + random.share();
                // From some hundred metres to a quarter of the planet.
                let radius = 300.0 * (0.25 * radius / 300.0).powf(random.share());
                let way = direction(&mut random);
                bodies.push(body(&mut random, planet.location, height, way, radius));
                height *= 1.5;
            }
            if bodies.len() == MOST_BODIES - 1 {
                break;
            }
            distance *= 1.4 + 0.8 * random.share();
            if distance > NEAR {
                break;
            }
        }
        Self { star, bodies }
    }

    /// The body that the camera should be relative to, if it is at a place relative to the body
    /// `now`: the first one to be seen in voxels. O(bodies).
    pub fn closest(&self, now: usize, position: Vector) -> usize {
        let remoteness = |index: usize| {
            let body = self.bodies[index];
            let distance = length(self.way(now, position, body.location));
            (distance - body.radius()) / body.loading_height()
        };
        let closest = (0..self.bodies.len())
            .map(|index| (remoteness(index), index))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match closest {
            Some((least, index)) if least < LEAD * remoteness(now) => index,
            _ => now,
        }
    }
    /// The way from a camera, which is at a place relative to the body `now`, to a location.
    pub fn way(&self, now: usize, position: Vector, to: Location) -> Vector {
        let way = to.from(self.bodies[now].location);
        sum([(1.0, way), (-1.0, position)])
    }
    /// How far such a camera is from the closest surface of the star or of any body but `now`, in
    /// metres, if it is outside of them. O(bodies).
    pub fn clearance(&self, now: usize, position: Vector) -> f64 {
        let star = (self.star.location, self.star.radius);
        let bodies = (self.bodies.iter().enumerate())
            .filter(|(index, _)| *index != now)
            .map(|(_, body)| (body.location, body.radius()));
        bodies
            .chain([star])
            .map(|(location, radius)| length(self.way(now, position, location)) - radius)
            .fold(f64::INFINITY, f64::min)
    }

    /// How far a fast way may lead such a camera at once in a direction of length one, in metres:
    /// to the closest thing, or further if it only passes that one. O(bodies).
    pub fn reach(&self, now: usize, position: Vector, direction: Vector) -> f64 {
        let star = (self.star.location, self.star.radius);
        let bodies = (self.bodies.iter()).map(|body| (body.location, body.radius()));
        let reach = |(location, radius)| {
            let way = self.way(now, position, location);
            let along = dot(way, direction).max(0.0);
            let beside = length(sum([(1.0, way), (-along, direction)]));
            let distance = length(way) - radius;
            distance * passing(beside / (NEAR + SPREAD * distance))
        };
        bodies
            .chain([star])
            .map(reach)
            .fold(f64::INFINITY, f64::min)
    }

    /// Where such a camera is.
    pub fn place(&self, now: usize, position: Vector) -> Location {
        self.bodies[now].location.beside(position)
    }
    /// What such a camera sees, with the stars around it. O(bodies).
    pub fn sky(&self, now: usize, position: Vector, stars: &Stars) -> Sky {
        let star = self.star;
        let sunlight = |to: Location| unit(star.location.from(to));
        let ball = |body: &Body| {
            let to_star = length(star.location.from(body.location));
            Ball {
                way: self.way(now, position, body.location),
                radius: body.radius(),
                sun: Some(sunlight(body.location)),
                light: star.light(to_star),
                roughness: body.terrain.whole_roughness(),
            }
        };
        let way = self.way(now, position, star.location);
        let star = Ball {
            way,
            radius: star.radius,
            sun: None,
            light: star.light(length(way)),
            roughness: 0.0,
        };
        Sky {
            sun: sunlight(self.bodies[now].location),
            ground: now,
            balls: self.bodies.iter().map(ball).chain([star]).collect(),
            stars: stars.in_view(self.place(now, position), self.star.location),
        }
    }
}

/// A star or a body as a camera sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    /// From the camera to its middle, in metres.
    pub way: Vector,
    pub radius: f64,
    /// The direction from there to the star, unless it is one.
    pub sun: Option<Vector>,
    /// The light that a star gives to the camera, or that falls on a body: as [`Star::light`].
    pub light: f64,
    /// That of all hills on it, as [`Terrain::whole_roughness`].
    pub roughness: f32,
}
impl Ball {
    /// Metres from the camera to where a line of sight touches it, or `None` from the inside.
    /// Of two balls, the one for which it is less stands in front of the other.
    pub fn tangent(&self) -> Option<f64> {
        let distance = length(self.way);
        let square = (distance - self.radius) * (distance + self.radius);
        (square > 0.0).then(|| square.sqrt())
    }
    /// How much of the light from the side of a body that faces the star reaches the camera: from
    /// 1 with the star behind the camera to 0 with it behind the body.
    pub fn phase(&self) -> f64 {
        let Some(sun) = self.sun else { return 1.0 };
        let cosine = (-dot(unit(self.way), sun)).clamp(-1.0, 1.0);
        let angle = cosine.acos();
        (angle.sin() + (PI - angle) * cosine) / PI
    }
}

/// What a camera sees in space.
#[derive(Clone, Debug)]
pub struct Sky {
    /// The direction from the body that the camera is relative to to the star.
    pub sun: Vector,
    /// Which of the balls that is.
    pub ground: usize,
    pub balls: Vec<Ball>,
    pub stars: StarsInView,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_are_exact_across_the_universe() {
        let start = Location::default();
        // 13 thousand million light-years.
        let far = start.beside([1.2e26, -4.0, 0.0]);
        let near = far.beside([0.001, 0.0, 1e7]);
        let way = near.from(far);
        assert!((way[0] - 0.001).abs() < 1e-9);
        assert_eq!(way[1..], [0.0, 1e7]);
        assert_eq!(far.from(start)[1], -4.0);
    }

    #[test]
    fn never_more_than_one_body_is_seen_in_voxels() {
        // Of stars of every power.
        let systems = (0..300).map(|index| {
            let location = Location::default().beside([1e17, 1e16 * f64::from(index), 0.0]);
            System::of(Star::new(location, 1e-4 * 1.07f64.powi(index)))
        });
        for system in systems.chain([System::home()]) {
            is_far_apart(&system);
        }
    }
    fn is_far_apart(system: &System) {
        assert!((1..MOST_BODIES).contains(&system.bodies.len()));
        for (index, body) in system.bodies.iter().enumerate() {
            for other in &system.bodies[..index] {
                let apart = length(body.location.from(other.location));
                let gap = apart - body.radius() - other.radius();
                let [one, two] = [body, other].map(Body::loading_height);
                assert!(gap > (one + two / LEAD).max(one / LEAD + two));
            }
            let to_star = length(body.location.from(system.star.location));
            assert!(to_star - system.star.radius > 10.0 * body.loading_height());
        }
    }

    #[test]
    fn a_camera_belongs_to_the_body_whose_voxels_it_sees() {
        let system = System::home();
        for (index, body) in system.bodies.iter().enumerate() {
            for (now, other) in system.bodies.iter().enumerate() {
                let height = body.radius() + LEAD * body.loading_height();
                let way = body.location.from(other.location);
                let position = sum([(1.0, way), (height, START)]);
                assert_eq!(system.closest(now, position), index, "from {now}");
                assert_eq!(
                    system.closest(index, START.map(|axis| axis * height)),
                    index
                );
            }
        }
    }

    #[test]
    fn the_sun_and_the_moon_are_as_bright_as_ours() {
        let system = System::home();
        let stars = Stars::new(system.star, || {}).unwrap();
        let sky = system.sky(0, START.map(|axis| axis * (EARTH_RADIUS + 2.0)), &stars);
        assert!(length(sum([(1.0, sky.sun), (-1.0, unit(SUN))])) < 1e-9);
        let magnitude = |light: f64| -2.5 * light.log10();
        let star = sky.balls.last().unwrap();
        assert!((magnitude(star.light) + 26.74).abs() < 0.01);
        assert_eq!(star.phase(), 1.0);
        // Ours is a dark grey, and three times as far away.
        let moon = sky.balls[1];
        let share = moon.radius / 3.844e8;
        let full = magnitude(moon.light * share * share * 2.0 / 3.0 * 0.12);
        assert!((full + 12.7).abs() < 0.5, "{full}");
        assert!((0.5..1.0).contains(&moon.phase()));
    }

    #[test]
    fn a_ball_is_seen_from_where_its_star_stands() {
        let ball = |sun: Vector| Ball {
            way: [0.0, 0.0, 10.0],
            radius: 1.0,
            sun: Some(sun),
            light: 1.0,
            roughness: 0.0,
        };
        assert_eq!(ball([0.0, 0.0, -1.0]).phase(), 1.0);
        assert!((ball([1.0, 0.0, 0.0]).phase() - 1.0 / PI).abs() < 1e-12);
        assert!(ball([0.0, 0.0, 1.0]).phase().abs() < 1e-12);
        assert_eq!(ball(START).tangent(), Some(99f64.sqrt()));
    }
}
