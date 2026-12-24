//! Which bodies there are in space, where they are, and how bright.

use crate::{
    galaxies::GalaxiesInView,
    random::Random,
    stars::{NEAR, StarsInView},
    stellar::{self, SUN_MAGNITUDE, brighter},
    terrain::Terrain,
    vector::{Vector, cross, dot, length, sum, unit},
    view::loading_height,
};
use std::f64::consts::PI;

/// The distance from Earth to the sun, in metres.
pub const ASTRONOMICAL_UNIT: f64 = 149_597_870_700.0;
/// The sun's light on Earth, of which the magnitude is -26,74, relative to a star of magnitude zero.
pub const SUNLIGHT: f64 = 4.97e10;
/// The most bodies around one star, itself included.
pub const MOST_BODIES: usize = 24;

/// A place in space, in steps of 2^-32 metres. The universe is 2^96 metres wide, which is 90 times as
/// wide as what can be observed from one place, and has no edge: beyond the largest number is the
/// smallest one again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location([i128; 3]);
const STEPS: f64 = (1u64 << 32) as f64;
impl Location {
    /// Any place in the universe.
    pub fn any(random: &mut Random) -> Self {
        Self([(); 3].map(|()| i128::from(random.bits(64)) << 64 | i128::from(random.bits(64))))
    }
    /// Some metres away from here, which may lead around the universe.
    // Turning numbers into whole ones of 128 bits is long.
    #[inline(never)]
    pub fn beside(self, way: Vector) -> Self {
        const AROUND: f64 = (1u128 << 127) as f64 * 2.0;
        Self(std::array::from_fn(|i| {
            let steps = (way[i] * STEPS).round();
            let left = steps - (steps / AROUND).round() * AROUND;
            self.0[i].wrapping_add(left as i128)
        }))
    }
    /// Some units of 2^`unit` steps further along each axis.
    pub fn further(self, unit: u32, way: [i64; 3]) -> Self {
        Self(std::array::from_fn(|i| {
            self.0[i].wrapping_add(i128::from(way[i]) << unit)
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
            let units = self.0[i].wrapping_sub(other.0[i]) >> unit;
            units.clamp(i32::MIN.into(), i32::MAX.into()) as i32
        })
    }
    /// The shortest way from another place to this one, in steps.
    pub fn steps_from(self, other: Self) -> [i128; 3] {
        std::array::from_fn(|i| self.0[i].wrapping_sub(other.0[i]))
    }
    /// The shortest way from another place to this one, in metres.
    pub fn from(self, other: Self) -> Vector {
        self.steps_from(other).map(|steps| steps as f64 / STEPS)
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
    /// In kelvins.
    pub temperature: f64,
}
impl Star {
    /// By its absolute magnitude and its temperature. O(1).
    pub fn new(location: Location, magnitude: f64, temperature: f64) -> Self {
        Self {
            location,
            radius: stellar::radius(magnitude, temperature),
            power: brighter(magnitude, SUN_MAGNITUDE),
            temperature,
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
    pub fn radius(&self) -> f64 {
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
    /// What belongs to a star: always the same for the same one.
    pub fn of(star: Star) -> Self {
        let [x, y, z] = star.location.cell(32).map(|axis| axis as u64);
        let mut random = Random::new(&[x, y, z]);
        // Planets stand around the star in one plane.
        let normal = random.direction();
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
        // Where water freezes, planets grow large.
        let cold = 2.7 * ASTRONOMICAL_UNIT * star.power.sqrt();
        for _ in 0..1 + random.bits(3) {
            let (sine, cosine) = (2.0 * PI * random.share()).sin_cos();
            let way = sum([(cosine, side), (sine, cross(normal, side))]);
            let is_giant = distance > cold && random.share() < 0.7;
            // From a third to a bit more than that of Earth, or from that of Neptune to that of
            // Jupiter. The largest moons are like ours, or like those of Jupiter.
            let [radius, largest] = if is_giant {
                let radius = 2.4e7 * 3f64.powf(random.share());
                [radius, 0.04 * radius]
            } else {
                let radius = 2e6 * 4f64.powf(random.share());
                [radius, 0.27 * radius]
            };
            let planet = body(&mut random, star.location, distance, way, radius);
            bodies.push(planet);
            let mut height = 6.0 * radius + 2e7;
            for _ in 0..random.bits(if is_giant { 2 } else { 1 }) {
                if bodies.len() == MOST_BODIES - 1 {
                    break;
                }
                height *= 1.0 + random.share();
                let radius = 1e3 * (1e-3 * largest).powf(random.share());
                let way = random.direction();
                bodies.push(body(&mut random, planet.location, height, way, radius));
                height *= 1.5;
            }
            distance *= 1.4 + 0.8 * random.share();
            if distance > 0.25 * NEAR || bodies.len() == MOST_BODIES - 1 {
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
    /// Where such a camera is.
    pub fn place(&self, now: usize, position: Vector) -> Location {
        self.bodies[now].location.beside(position)
    }
    /// What such a camera sees, with the stars and the galaxies around it. O(bodies).
    pub fn sky(
        &self,
        now: usize,
        position: Vector,
        stars: StarsInView,
        galaxies: GalaxiesInView,
    ) -> Sky {
        let star = self.star;
        let sunlight = |to: Location| unit(star.location.from(to));
        let ball = |body: &Body| {
            let to_star = length(star.location.from(body.location));
            Ball {
                way: self.way(now, position, body.location),
                radius: body.radius(),
                sun: Some(sunlight(body.location)),
                light: star.light(to_star),
                colour: [1.0; 3],
                roughness: body.terrain.whole_roughness(),
            }
        };
        let way = self.way(now, position, star.location);
        let star = Ball {
            way,
            radius: star.radius,
            sun: None,
            light: star.light(length(way)),
            colour: stellar::screen_colour(star.temperature),
            roughness: 0.0,
        };
        Sky {
            sun: sunlight(self.bodies[now].location),
            ground: now,
            balls: self.bodies.iter().map(ball).chain([star]).collect(),
            place: self.place(now, position),
            motion: Vector::default(),
            star: self.star.location,
            stars,
            galaxies,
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
    /// Of the light that it gives or sends back, as [`stellar::screen_colour`].
    pub colour: [f64; 3],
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
    /// That of the camera.
    pub place: Location,
    /// Its way since the last image, in metres.
    pub motion: Vector,
    /// That of the star of the bodies, which is one of the balls and not one of the stars.
    pub star: Location,
    pub stars: StarsInView,
    pub galaxies: GalaxiesInView,
}

#[cfg(test)]
impl System {
    /// That of a star like the sun, for tests.
    pub fn some() -> Self {
        let sun = (SUN_MAGNITUDE, stellar::SUN_TEMPERATURE);
        Self::of(Star::new(Location::default(), sun.0, sun.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::START;

    #[test]
    fn locations_are_exact_across_the_universe() {
        let start = Location::default();
        // 13 billion light-years.
        let far = start.beside([1.2e26, -4.0, 0.0]);
        let near = far.beside([0.001, 0.0, 1e7]);
        let way = near.from(far);
        assert!((way[0] - 0.001).abs() < 1e-9);
        assert_eq!(way[1..], [0.0, 1e7]);
        assert_eq!(far.from(start)[1], -4.0);
        // Once around it, and a bit more.
        assert_eq!(
            start
                .beside([2f64.powi(96), 0.0, -(2f64.powi(96) + 2f64.powi(50))])
                .from(start),
            [0.0, 0.0, -(2f64.powi(50))]
        );
    }

    #[test]
    fn never_more_than_one_body_is_seen_in_voxels() {
        // Of stars of every power.
        let systems = (0..300).map(|index| {
            let location = Location::default().beside([1e17, 1e16 * f64::from(index), 0.0]);
            let share = f64::from(index) / 300.0;
            System::of(Star::new(
                location,
                14.0 - 20.0 * share,
                3000.0 * 10f64.powf(share),
            ))
        });
        for system in systems.chain([System::some()]) {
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
        let system = System::some();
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
    fn a_planet_is_as_bright_in_the_sky_as_its_star_makes_it() {
        let system = System::some();
        let planet = system.bodies[0];
        let position = START.map(|axis| axis * (planet.radius() + 2.0));
        let sky = system.sky(0, position, StarsInView::none(), GalaxiesInView::none());
        let to_star = system.star.location.from(planet.location);
        assert!(length(sum([(1.0, sky.sun), (-1.0, unit(to_star))])) < 1e-9);
        let magnitude = |light: f64| -2.5 * light.log10();
        let star = sky.balls.last().unwrap();
        assert_eq!(star.phase(), 1.0);
        // The sun has a magnitude of -26,74 from as far away as Earth is.
        let away = length(star.way) / ASTRONOMICAL_UNIT;
        let expected = -26.74 + 5.0 * away.log10();
        assert!((magnitude(star.light) - expected).abs() < 0.01);
        for ball in &sky.balls[1..system.bodies.len()] {
            assert!((0.0..1.0).contains(&ball.phase()));
        }
    }

    #[test]
    fn a_ball_is_seen_from_where_its_star_stands() {
        let ball = |sun: Vector| Ball {
            way: [0.0, 0.0, 10.0],
            radius: 1.0,
            sun: Some(sun),
            light: 1.0,
            colour: [1.0; 3],
            roughness: 0.0,
        };
        assert_eq!(ball([0.0, 0.0, -1.0]).phase(), 1.0);
        assert!((ball([1.0, 0.0, 0.0]).phase() - 1.0 / PI).abs() < 1e-12);
        assert!(ball([0.0, 0.0, 1.0]).phase().abs() < 1e-12);
        assert_eq!(ball(START).tangent(), Some(99f64.sqrt()));
    }
}
