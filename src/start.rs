//! Where a game starts: on some planet of some star in some galaxy of the one universe.

use crate::{
    population::{CLASSES, Class, Host},
    random::Random,
    stellar::SUN_RADIUS,
    universe::{Body, Star, System},
    vector::{Vector, cross, dot, length, sum, unit},
    web::Universe,
};
use std::{
    f64::consts::PI,
    hash::{BuildHasher, RandomState},
    ops::ControlFlow,
    sync::Arc,
};

pub struct Start {
    pub universe: Arc<Universe>,
    pub host: Arc<Host>,
    pub system: System,
    /// The planet's place among all bodies of the system.
    pub body: usize,
    /// The direction from its centre to the place on it.
    pub up: Vector,
    /// Along the ground, away from the star, but not quite.
    pub ahead: Vector,
}
impl Start {
    /// Another place each time. O(texels).
    pub fn anywhere() -> Self {
        // The only source of chance in the standard library.
        Self::new(RandomState::new().hash_one(0))
    }
    /// The place that belongs to a seed. O(texels).
    pub fn new(seed: u64) -> Self {
        /// Stars to look at in a galaxy before trying another one.
        const TRIES: u32 = 400;
        let universe = Arc::new(Universe::default());
        let mut random = Random::new(&[seed, 7]);
        loop {
            let galaxy = universe.any(&mut random);
            let host = Host::new(galaxy, galaxy.build());
            for _ in 0..TRIES {
                let Some(star) = any_star(&host, &mut random) else {
                    continue;
                };
                let system = System::of(star);
                let Some(body) = system.bodies.iter().position(is_good) else {
                    continue;
                };
                let [up, ahead] = ground(&system, body, &mut random);
                return Self {
                    universe,
                    host: Arc::new(host),
                    system,
                    body,
                    up,
                    ahead,
                };
            }
        }
    }
}
/// Whether a new game can start on a body: a planet or a moon from the size of Mars to a bit more than
/// that of Earth.
fn is_good(body: &Body) -> bool {
    (3.3e6..8e6).contains(&body.radius())
}
/// One of the stars that are neither giants nor embers. O(stars).
fn any_star(host: &Host, random: &mut Random) -> Option<Star> {
    /// Absolute magnitudes.
    const POWERS: [f64; 2] = [2.5, 8.0];
    /// Times the sun.
    const RADII: [f64; 2] = [0.4, 2.5];
    let magnitude = POWERS[0] + (POWERS[1] - POWERS[0]) * random.share();
    let classes: [Class; CLASSES] = Class::all();
    let class = classes.iter().find(|class| class.has(magnitude))?;
    let place = host.any_place(random);
    let mut found = Vec::new();
    // However faint they are from there.
    let faintest = f64::NEG_INFINITY;
    host.stars(
        class,
        host.location(place),
        faintest,
        class.width(),
        &mut |star| {
            if (RADII[0]..RADII[1]).contains(&(star.radius / SUN_RADIUS)) {
                found.push(star);
            }
            ControlFlow::Continue(())
        },
    );
    let index = random.share() * found.len() as f64;
    found.get(index as usize).copied()
}
/// Up and ahead at some place on a body where the star stands well above the ground. O(1).
fn ground(system: &System, body: usize, random: &mut Random) -> [Vector; 2] {
    let sun = unit(system.star.location.from(system.bodies[body].location));
    let beside = loop {
        let way = cross(sun, random.direction());
        if length(way) > 0.1 {
            break unit(way);
        }
    };
    let below = (60.0 - 25.0 * random.share()) * PI / 180.0;
    let up = sum([(below.cos(), sun), (below.sin(), beside)]);
    // Along the ground: towards the star, and at right angles to that.
    let near = unit(sum([(1.0, sun), (-dot(sun, up), up)]));
    let aside = 50.0 * PI / 180.0 * if random.share() < 0.5 { 1.0 } else { -1.0 };
    let ahead = sum([(-aside.cos(), near), (aside.sin(), cross(up, near))]);
    [up, ahead]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_starts_on_a_planet_with_its_star_in_the_sky() {
        for seed in 0..3 {
            let start = Start::new(seed);
            let planet = start.system.bodies[start.body];
            assert!(is_good(&planet));
            let sun = unit(start.system.star.location.from(planet.location));
            let height = dot(sun, start.up).asin().to_degrees();
            assert!((25.0..60.0).contains(&height), "{height}");
            assert!(dot(start.up, start.ahead).abs() < 1e-12);
            assert!((length(start.ahead) - 1.0).abs() < 1e-12);
            assert!(dot(sun, start.ahead) < 0.0);
            // The same seed leads to the same place.
            let again = Start::new(seed);
            assert_eq!(again.system, start.system);
            assert_eq!((again.body, again.up), (start.body, start.up));
        }
    }
}
