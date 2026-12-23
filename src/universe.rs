//! Which bodies there are in space, where they are, and how bright.

use crate::{
    camera::Camera,
    population::Random,
    shape::Shape,
    stars::{NEAR, SPREAD, Stars, StarsInView, passing},
    terrain::{DEFAULT_SEED, Terrain},
    vector::{Vector, cross, dot, length, sum, unit},
    view::loading_height,
    world::{START, SUN},
};
use std::f64::consts::PI;

/// The distance from Earth to the sun, in metres.
pub const ASTRONOMICAL_UNIT: f64 = 149_597_870_700.0;
/// The sun's light on Earth, of which the magnitude is -26,74, relative to a star of magnitude zero.
pub const SUNLIGHT: f64 = 4.97e10;
/// The most bodies around one star, itself included.
pub const MOST_BODIES: usize = 24;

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
    pub shape: Shape,
}
impl Body {
    /// Looks north from some metres above the ground, in a direction in its round space.
    pub fn camera(&self, direction: Vector, height: f64, pitch: f64) -> Camera {
        let distance = self.terrain.ground(direction) + height;
        Camera::new(self.shape, direction, distance, pitch)
    }
    /// With `seed` for its hills.
    fn new(location: Location, seed: u32, size: Size) -> Self {
        let (terrain, shape) = match size {
            Size::Round(lengths) => {
                let (shape, radius) = Shape::of(lengths);
                (Terrain::new(seed, radius), shape)
            }
            Size::Irregular(lengths) => {
                let (shape, radius) = Shape::of(lengths);
                (Terrain::irregular(seed, radius, shape), Shape::ROUND)
            }
        };
        Self {
            location,
            terrain,
            shape,
        }
    }
    /// From how far above its summit it is seen in voxels, in metres of its round space.
    fn loading_height(&self) -> f64 {
        loading_height(self.terrain)
    }
    /// The mean one.
    fn radius(&self) -> f64 {
        self.terrain.globe().radius
    }
    /// How far from its middle all of its ground is at most, in metres of its round space.
    fn summit(&self) -> f64 {
        self.terrain.globe().distance(self.terrain.range()[1])
    }
    /// How far above its summit the end of a way from its middle is, in metres of its round space.
    fn height(&self, way: Vector) -> f64 {
        length(self.shape.round(way)) - self.summit()
    }
}
/// Half of the lengths of a body in metres: across its equator both ways, with the pole-to-pole one
/// in between, as that is the grid's second axis.
#[derive(Clone, Copy)]
enum Size {
    /// Of one whose own weight has pulled it into the shape of a drop that turns.
    Round(Vector),
    /// Of one that is too small for that.
    Irregular(Vector),
}

/// Moons with a smaller radius than this, in metres, are too light to pull themselves into a ball.
const ROUND_RADIUS: f64 = 2e5;
/// By how much closer another body or star has to be before a camera is relative to that one, so
/// that it does not go back and forth between two.
pub const LEAD: f64 = 0.9;

/// A planet of the sun and those of its moons that the game has.
struct Planet {
    /// Its mean distance from the sun, in astronomical units.
    distance: f64,
    /// Its mean longitude on 1 January 2000, in degrees.
    longitude: f64,
    size: Size,
    moons: &'static [Moon],
}
struct Moon {
    /// The mean one from the planet, in kilometres.
    distance: f64,
    size: Size,
}
const fn planet(distance: f64, longitude: f64, size: Size, moons: &'static [Moon]) -> Planet {
    Planet {
        distance,
        longitude,
        size,
        moons,
    }
}
const fn moon(distance: f64, size: Size) -> Moon {
    Moon { distance, size }
}
/// With half of the lengths in kilometres: two across the equator, and the one from pole to pole.
const fn round([a, b, pole]: [f64; 3]) -> Size {
    Size::Round([1e3 * a, 1e3 * pole, 1e3 * b])
}
const fn irregular([a, b, pole]: [f64; 3]) -> Size {
    Size::Irregular([1e3 * a, 1e3 * pole, 1e3 * b])
}
/// Earth and its moon come first, and then everything else by its distance from the sun. All of it
/// is from the Jet Propulsion Laboratory: distances and longitudes from <https://ssd.jpl.nasa.gov>,
/// and sizes from <https://naif.jpl.nasa.gov/pub/naif/generic_kernels/pck/pck00011.tpc>. Only the
/// longitudes of the asteroids are any.
const PLANETS: [Planet; 12] = [
    planet(
        1.0,
        100.46,
        round([6378.1366, 6378.1366, 6356.7519]),
        &[moon(384_400.0, round([1737.4; 3]))],
    ),
    // Mercury and Venus.
    planet(0.387, 252.25, round([2440.53, 2440.53, 2438.26]), &[]),
    planet(0.723, 181.98, round([6051.8; 3]), &[]),
    // The asteroid Bennu, which comes close to Earth.
    planet(1.13, 0.0, irregular([0.252, 0.246, 0.228]), &[]),
    // Mars with Deimos.
    planet(
        1.524,
        355.45,
        round([3396.19, 3396.19, 3376.2]),
        &[moon(23_457.0, irregular([7.8, 6.0, 5.1]))],
    ),
    // The asteroid Vesta and the dwarf planet Ceres.
    planet(2.36, 210.0, irregular([289.0, 280.0, 229.0]), &[]),
    planet(2.77, 160.0, round([487.3, 487.3, 446.0]), &[]),
    // Jupiter with Io, Europa, Ganymede, and Callisto.
    planet(
        5.203,
        34.40,
        round([71_492.0, 71_492.0, 66_854.0]),
        &[
            moon(421_800.0, round([1829.4, 1819.4, 1815.7])),
            moon(671_100.0, round([1562.6, 1560.3, 1559.5])),
            moon(1_070_400.0, round([2631.2; 3])),
            moon(1_882_700.0, round([2410.3; 3])),
        ],
    ),
    // Saturn with Enceladus and Titan.
    planet(
        9.537,
        49.94,
        round([60_268.0, 60_268.0, 54_364.0]),
        &[
            moon(238_400.0, round([256.6, 251.4, 248.3])),
            moon(1_221_900.0, round([2575.15, 2574.78, 2574.47])),
        ],
    ),
    // Uranus with Titania.
    planet(
        19.19,
        313.23,
        round([25_559.0, 25_559.0, 24_973.0]),
        &[moon(436_300.0, round([788.9; 3]))],
    ),
    // Neptune with Triton.
    planet(
        30.07,
        304.88,
        round([24_764.0, 24_764.0, 24_341.0]),
        &[moon(354_800.0, round([1352.6; 3]))],
    ),
    // Pluto.
    planet(39.48, 238.93, round([1188.3; 3]), &[]),
];

/// A star with everything that belongs to it. Nothing in it moves.
#[derive(Clone, Debug, PartialEq)]
pub struct System {
    pub star: Star,
    /// Any two are so far apart that never more than one is seen in voxels, and that the camera is
    /// relative to it by then.
    pub bodies: Vec<Body>,
}
impl System {
    /// Where the game starts: on the first body. All distances and sizes are those of the solar
    /// system. O(bodies).
    pub fn home() -> Self {
        /// From the planet to its moon: in sight from the start, to the north and a little to the
        /// right.
        const MOON: Vector = [-0.249, 0.961, -0.076];
        let star = Star::new(Location::default(), 1.0);
        // All planets stand in one plane, and the first one where the sun shines on the start.
        let beside = unit(cross(SUN, START));
        let around = |degrees: f64| {
            let (sine, cosine) = degrees.to_radians().sin_cos();
            sum([(-cosine, unit(SUN)), (sine, beside)])
        };
        let mut bodies = Vec::new();
        let mut add = |middle: Location, way: Vector, metres: f64, size: Size| {
            let seed = match bodies.len() as u32 {
                0 => DEFAULT_SEED,
                index => index,
            };
            let location = middle.beside(way.map(|axis| axis * metres));
            bodies.push(Body::new(location, seed, size));
            location
        };
        for (number, planet) in PLANETS.iter().enumerate() {
            let way = around(planet.longitude - PLANETS[0].longitude);
            let metres = planet.distance * ASTRONOMICAL_UNIT;
            let location = add(star.location, way, metres, planet.size);
            for (index, moon) in (0u32..).zip(planet.moons) {
                // The others stand a third of a turn apart.
                let way = match number {
                    0 => unit(MOON),
                    _ => around(120.0 * f64::from(index)),
                };
                add(location, way, 1e3 * moon.distance, moon.size);
            }
        }
        Self { star, bodies }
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
        let body = |random: &mut Random, middle: Location, distance: f64, way, size| {
            let location = middle.beside(unit(way).map(|axis: f64| axis * distance));
            Body::new(location, random.bits(32) as u32, size)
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
            //
            // The faster a planet turns, the more it bulges: Earth by 1/298 in 24 hours, and
            // Jupiter by 1/15 in 9,9 hours. They turn in 10 to 40 hours, or giants in 10 to 20.
            let [radius, largest, flattening] = if is_giant {
                let radius = 2.4e7 * 3f64.powf(random.share());
                let share = 9.9 / (10.0 * 2f64.powf(random.share()));
                [radius, 0.04 * radius, share * share / 15.4]
            } else {
                let radius = 2e6 * 4f64.powf(random.share());
                let share = 24.0 / (10.0 * 4f64.powf(random.share()));
                [radius, 0.27 * radius, share * share / 298.0]
            };
            let lengths = [radius, radius * (1.0 - flattening), radius];
            let planet = body(
                &mut random,
                star.location,
                distance,
                way,
                Size::Round(lengths),
            );
            bodies.push(planet);
            let mut height = 6.0 * radius + 2e7;
            for _ in 0..random.bits(if is_giant { 2 } else { 1 }) {
                if bodies.len() == MOST_BODIES - 1 {
                    break;
                }
                height *= 1.0 + random.share();
                let radius = 1e3 * (1e-3 * largest).powf(random.share());
                let way = direction(&mut random);
                // The smaller, the further from round.
                let strangeness = 1.0 - radius / ROUND_RADIUS;
                let size = if strangeness > 0.0 {
                    let middle = 1.0 - strangeness * (0.05 + 0.25 * random.share());
                    let least = middle * (1.0 - strangeness * (0.05 + 0.15 * random.share()));
                    Size::Irregular([1.0, least, middle].map(|length| length * radius))
                } else {
                    Size::Round([radius; 3])
                };
                bodies.push(body(&mut random, planet.location, height, way, size));
                height *= 1.5;
            }
            distance *= 1.4 + 0.8 * random.share();
            if distance > NEAR || bodies.len() == MOST_BODIES - 1 {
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
            body.height(self.way(now, position, body.location)) / body.loading_height()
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
        let star = length(self.way(now, position, self.star.location)) - self.star.radius;
        (self.bodies.iter().enumerate())
            .filter(|(index, _)| *index != now)
            // No less than that is left in real space.
            .map(|(_, body)| {
                body.height(self.way(now, position, body.location)) * body.shape.shortest()
            })
            .fold(star, f64::min)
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
                shape: body.terrain.shape().unwrap_or(body.shape),
                grid: body.shape,
                sun: Some(sunlight(body.location)),
                light: star.light(to_star),
                roughness: body.terrain.whole_roughness(),
            }
        };
        let way = self.way(now, position, star.location);
        let star = Ball {
            way,
            radius: star.radius,
            shape: Shape::ROUND,
            grid: Shape::ROUND,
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
    /// That of a ball as large as it, and the shape that it has instead.
    pub radius: f64,
    pub shape: Shape,
    /// The shape that its grid is stretched to.
    pub grid: Shape,
    /// The direction from there to the star, unless it is one.
    pub sun: Option<Vector>,
    /// The light that a star gives to the camera, or that falls on a body: as [`Star::light`].
    pub light: f64,
    /// That of all hills on it, as [`Terrain::whole_roughness`].
    pub roughness: f32,
}
impl Ball {
    /// Metres from the camera to where a line of sight touches it in its round space, or `None`
    /// from the inside. Of two balls, the one for which it is less stands in front of the other.
    pub fn tangent(&self) -> Option<f64> {
        let distance = length(self.shape.round(self.way));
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
    use crate::world::EARTH_RADIUS;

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
                let [near, far] = [body, other].map(|body| body.summit() * body.shape.longest());
                let gap = apart - near - far;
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
                let height = body.summit() + LEAD * body.loading_height();
                let above = body.shape.real(START.map(|axis| axis * height));
                let way = body.location.from(other.location);
                let position = sum([(1.0, way), (1.0, above)]);
                assert_eq!(system.closest(now, position), index, "from {now}");
                assert_eq!(system.closest(index, above), index);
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
        // Ours is a dark grey.
        let moon = sky.balls[1];
        let share = moon.radius / length(moon.way);
        let full = magnitude(moon.light * share * share * 2.0 / 3.0 * 0.12);
        assert!((full + 12.7).abs() < 0.5, "{full}");
        assert!((0.5..1.0).contains(&moon.phase()));
    }

    #[test]
    fn a_ball_is_seen_from_where_its_star_stands() {
        let ball = |sun: Vector| Ball {
            way: [0.0, 0.0, 10.0],
            radius: 1.0,
            shape: Shape::ROUND,
            grid: Shape::ROUND,
            sun: Some(sun),
            light: 1.0,
            roughness: 0.0,
        };
        assert_eq!(ball([0.0, 0.0, -1.0]).phase(), 1.0);
        assert!((ball([1.0, 0.0, 0.0]).phase() - 1.0 / PI).abs() < 1e-12);
        assert!(ball([0.0, 0.0, 1.0]).phase().abs() < 1e-12);
        assert_eq!(ball(START).tangent(), Some(99f64.sqrt()));
    }

    #[test]
    fn small_bodies_are_irregular_and_large_ones_are_not() {
        let systems = (0..300).map(|index| {
            let location = Location::default().beside([1e17, 1e16 * f64::from(index), 0.0]);
            System::of(Star::new(location, 1e-4 * 1.07f64.powi(index)))
        });
        let [mut irregular, mut round] = [0, 0];
        for body in systems.flat_map(|system| system.bodies) {
            let radius = body.radius();
            let grid = body.shape.longest() / body.shape.shortest();
            // The way up on the grid is never far from the one at right angles to the ground.
            assert!(grid < 1.075, "{grid}");
            match body.terrain.shape() {
                Some(shape) => {
                    irregular += 1;
                    assert!(radius < ROUND_RADIUS && grid == 1.0);
                    let ratio = shape.longest() / shape.shortest();
                    assert!((1.0..1.8).contains(&ratio), "{ratio}");
                }
                None => {
                    round += 1;
                    assert!(radius >= ROUND_RADIUS);
                }
            }
        }
        assert!(irregular > 100 && round > 100, "{irregular} and {round}");
        let home = System::home();
        let names = [4, 6, 7];
        for (index, body) in home.bodies.iter().enumerate() {
            assert_eq!(body.terrain.shape().is_some(), names.contains(&index));
        }
    }
}
