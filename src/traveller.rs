//! The player's way through space.

use crate::{
    camera::{Camera, Movement, Surroundings},
    galaxies::Galaxies,
    pace::Pace,
    population::PARSEC,
    stars::{NEAR, Stars},
    start::Start,
    terrain::Terrain,
    universe::{LEAD, Location, Sky, Star, System},
    vector::{length, sum},
};
use std::{io, time::Instant};

/// A camera among stars and the bodies around them.
pub struct Traveller {
    /// The star that is the closest one, and what belongs to it. Between stars, it is the last one
    /// that was.
    system: System,
    /// The body that the camera's place is relative to.
    now: usize,
    pub camera: Camera,
    stars: Stars,
    galaxies: Galaxies,
    /// How many metres the camera can go before it may have come close to another star.
    clear: f64,
    pace: Pace,
    /// Of the camera, in metres per second.
    speed: f64,
    /// Where the camera was in the last image, and whether stars moved in it.
    seen: (Location, bool),
}
impl Traveller {
    /// Two metres above the ground where a game starts, looking slightly down. `notify` runs on other
    /// threads whenever there are other stars or galaxies to be seen.
    pub fn new(start: Start, notify: impl Fn() + Send + Clone + 'static) -> io::Result<Self> {
        let Start {
            universe,
            host,
            system,
            body,
            up,
            ahead,
        } = start;
        let ground = system.bodies[body].terrain.ground(up);
        Ok(Self {
            system,
            now: body,
            camera: Camera::towards(ahead, up, ground + 2.0, f64::to_radians(-10.0)),
            stars: Stars::new(notify.clone())?,
            galaxies: Galaxies::new(universe, host, notify)?,
            clear: 0.0,
            pace: Pace::new(),
            speed: 0.0,
            seen: (Location::default(), false),
        })
    }
    /// Of the camera, in metres per second.
    pub fn speed(&self) -> f64 {
        self.speed
    }
    /// That of the body which the camera's place is relative to.
    pub fn terrain(&self) -> Terrain {
        self.system.bodies[self.now].terrain
    }
    /// What the camera shows of the body around it. From further in than its core, where there are
    /// no voxels, that is the same as from there: nothing.
    pub fn eye(&self) -> Camera {
        self.camera.outside(self.terrain().globe().core())
    }
    /// What there is to be seen in the next image, in which stars show how far they have moved
    /// since the one before. O(bodies).
    pub fn sky(&mut self) -> Sky {
        /// Metres that are too few to be seen between stars.
        const LEAST: f64 = 1e-6 * PARSEC;
        let (stars, galaxies) = (self.stars.in_view(), self.galaxies.in_view());
        let mut sky = (self.system).sky(self.now, self.camera.position, stars, galaxies);
        let motion = sky.place.from(self.seen.0);
        let is_moving = length(motion) > LEAST && self.seen.0 != Location::default();
        if is_moving {
            sky.motion = motion;
        }
        self.seen = (sky.place, is_moving);
        sky
    }
    /// Whether the last image is no longer right even if the camera stands: stars moved in it, or they
    /// are still getting brighter.
    pub fn is_passing(&self) -> bool {
        self.seen.1 || self.stars.is_fading()
    }
    /// Keeps the stars and the galaxies right for where the camera is. Returns whether there are other
    /// ones to be seen now. O(neighbours).
    pub fn update_stars(&mut self) -> bool {
        let place = self.place();
        let has_galaxies = self.galaxies.follow(place, self.speed);
        let has_stars = (self.stars).follow(self.galaxies.host(), place, self.speed);
        if has_stars {
            self.clear = 0.0;
        }
        has_galaxies || has_stars
    }
    fn place(&self) -> Location {
        self.system.place(self.now, self.camera.position)
    }
    /// O(BLOCK_EDGE).
    fn surroundings(&self) -> Surroundings {
        Surroundings::above(self.terrain(), self.camera.position)
    }

    /// Turns the view by counts of the mouse. O(BLOCK_EDGE).
    pub fn look(&mut self, right: f32, up: f32) {
        if right != 0.0 || up != 0.0 {
            let around = self.surroundings();
            self.camera.look(right, up, &around);
        }
    }
    /// Changes the speed by notches of the wheel that it has turned until some moment.
    pub fn hurry(&mut self, notches: f32, at: Instant) {
        self.pace.turn(f64::from(notches), at);
    }
    /// Moves for `elapsed` seconds. Returns whether the camera's place is relative to another body
    /// now. O(BLOCK_EDGE + bodies), and O(stars) once for about every star that it passes.
    pub fn go(&mut self, movement: Movement, elapsed: f32) -> bool {
        let before = self.place();
        let is_new = self.advance(movement, elapsed);
        self.speed = length(self.place().from(before)) / f64::from(elapsed).max(1e-6);
        is_new
    }
    /// What [`Self::go`] does, but for the speed that comes of it.
    fn advance(&mut self, movement: Movement, elapsed: f32) -> bool {
        let (place, around) = (self.camera.position, self.surroundings());
        let speed = self.pace.speed(movement.sprinting);
        self.camera.update(movement, speed, elapsed, &around);
        self.clear -= length(sum([(1.0, self.camera.position), (-1.0, place)]));
        // New stars can have come up around a camera that stands, too.
        if self.clear <= 0.0
            && let Some(star) = self.arrival()
        {
            self.enter(System::of(star));
            return true;
        }
        if self.camera.position == place {
            return false;
        }
        let before = self.system.bodies[self.now];
        let next = self.system.closest(self.now, self.camera.position);
        if next == self.now {
            return false;
        }
        let way = before.location.from(self.system.bodies[next].location);
        self.camera.position = sum([(1.0, self.camera.position), (1.0, way)]);
        self.now = next;
        true
    }
    /// The star that the camera has come close to, if that is another one now, and otherwise how
    /// far any is from that. O(stars).
    fn arrival(&mut self) -> Option<Star> {
        /// Metres that make no difference to what can be seen of a star's bodies.
        const FEW: f64 = NEAR / 8.0;
        let place = self.place();
        let star = self.stars.nearest(place)?;
        let [distance, last] =
            [star, self.system.star].map(|star| length(star.location.from(place)));
        self.clear = (distance - NEAR).max(FEW);
        let is_other = star.location != self.system.star.location;
        (is_other && distance < NEAR.min(LEAD * last)).then_some(star)
    }
    /// Makes another star the one that the camera is next to.
    fn enter(&mut self, system: System) {
        let place = self.place();
        self.system = system;
        self.now = 0;
        self.camera.position = place.from(self.system.bodies[0].location);
        let next = self.system.closest(0, self.camera.position);
        self.camera.position = place.from(self.system.bodies[next].location);
        self.now = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        population::Host,
        vector::{Vector, cross, dot, unit},
        web::Universe,
        world::START,
    };
    use std::sync::Arc;

    const ELAPSED: f32 = 1.0 / 64.0;
    const AHEAD: Movement = Movement {
        rightward: 0.0,
        upward: 0.0,
        forward: 1.0,
        roll: 0.0,
        sprinting: false,
    };
    const RISE: Movement = Movement {
        upward: 1.0,
        forward: 0.0,
        ..AHEAD
    };

    /// On the first body of a system, in the galaxy that all tests share.
    fn new(system: System) -> Traveller {
        let start = Start {
            universe: Arc::new(Universe::default()),
            host: Host::some(),
            system,
            body: 0,
            up: START,
            ahead: unit(cross(START, [1.0, 0.0, 0.0])),
        };
        Traveller::new(start, || {}).unwrap()
    }
    impl Traveller {
        /// Waits until all stars and galaxies around are known.
        fn complete(&mut self) {
            let place = self.place();
            self.galaxies.complete(place);
            self.stars.complete(self.galaxies.host(), place);
        }
        /// Turns the camera to look along a direction.
        fn face(&mut self, ahead: Vector) {
            let camera = &mut self.camera;
            camera.ahead = unit(ahead);
            let right = cross(camera.above, camera.ahead);
            camera.above = unit(cross(camera.ahead, right));
        }
        /// The way to some place, in metres.
        fn way(&self, to: Location) -> Vector {
            self.system.way(self.now, self.camera.position, to)
        }
        /// Stands on a body from where something is high in the sky.
        fn stand(&mut self, on: usize, below: Location) {
            let body = self.system.bodies[on];
            let up = unit(below.from(body.location));
            let up = unit(sum([(1.0, up), (0.5, unit(cross(up, [0.0, 1.0, 0.0])))]));
            self.now = on;
            self.camera = Camera::new(up, body.terrain.ground(up) + 2.0, 0.0);
        }
        /// Metres above the ground.
        fn height(&self) -> f64 {
            length(self.camera.position) - self.surroundings().ground
        }
        /// Moves on, and returns the way that this has led, and whether the body has changed.
        fn step(&mut self, movement: Movement) -> (Vector, bool) {
            let star = self.system.star.location;
            let before = self.way(star);
            let is_new = self.go(movement, ELAPSED);
            (sum([(1.0, before), (-1.0, self.way(star))]), is_new)
        }
        /// Moves on for some seconds, always as fast as the player has chosen.
        fn fly(&mut self, movement: Movement, seconds: f32, speed: f64) {
            self.pace = Pace::of(speed);
            for step in 0..(seconds / ELAPSED) as u32 {
                let (moved, _) = self.step(movement);
                let error = length(moved) / f64::from(ELAPSED) / speed - 1.0;
                assert!(error.abs() < 1e-3, "{step}: {error} of {speed}");
            }
        }
    }

    #[test]
    fn a_flight_is_as_fast_as_the_player_says_wherever_it_leads() {
        // Around the planet, over all of its hills.
        let mut traveller = new(System::some());
        let height = traveller.terrain().globe().radius + 1000.0;
        traveller.camera = Camera::new(START, height, 0.0);
        for speed in [1.0, 300.0, 1e5] {
            traveller.fly(AHEAD, 5.0, speed);
        }
        // Up from there, and past the moon.
        for speed in [300.0, 1e5, 1e8] {
            traveller.fly(RISE, 5.0, speed);
        }
        // Between the stars, and through their middle.
        traveller.camera.position = START.map(|axis| axis * 1e8);
        for speed in [1e-3, 1.0, 30.0] {
            let start = (traveller.place(), traveller.camera);
            traveller.fly(AHEAD, 5.0, speed * PARSEC);
            let way = traveller.place().from(start.0);
            assert!(dot(unit(way), start.1.ahead) > 1.0 - 1e-12);
            assert_eq!(traveller.camera.ahead, start.1.ahead);
        }
    }

    #[test]
    fn nothing_that_a_flight_leads_through_slows_it_down() {
        let system = System::some();
        for (index, body) in system.bodies.iter().enumerate() {
            let radius = body.terrain.globe().radius;
            let mut traveller = new(system.clone());
            let start = Camera::new(START, 10.0 * radius, 0.0);
            (traveller.now, traveller.camera) = (index, start);
            let ahead = sum([(-1.0, start.position), (0.1 * radius, start.right())]);
            traveller.face(ahead);
            traveller.fly(AHEAD, 10.0, 2.0 * radius);
            // It may be relative to a moon by now.
            let way = (traveller.place()).from(system.place(index, start.position));
            assert!(dot(unit(way), unit(ahead)) > 1.0 - 1e-9, "{index}");
        }
        let mut traveller = new(system.clone());
        traveller.camera.position = [0.0, 1e9, 0.0];
        let to_star = traveller.way(system.star.location);
        traveller.face(to_star);
        traveller.fly(AHEAD, 10.0, 0.2 * length(to_star));
        assert!(length(traveller.way(system.star.location)) > 0.9 * length(to_star));
    }

    #[test]
    fn a_flight_leads_to_another_star_and_on_to_its_planets() {
        let mut traveller = new(System::some());
        traveller.camera.position = START.map(|axis| axis * 1e8);
        traveller.complete();
        let seen = traveller.stars.seen_from(traveller.place());
        for star in seen.iter().step_by(60_000) {
            // As a player who slows down on the way.
            while length(traveller.way(star.location)) > 1e9 {
                traveller.face(traveller.way(star.location));
                let speed = 3.0 * length(traveller.way(star.location));
                traveller.pace = Pace::of(speed.min(30.0 * PARSEC));
                traveller.update_stars();
                traveller.go(AHEAD, ELAPSED);
            }
            // It may take the thread that lists the stars until now to know this one again.
            traveller.complete();
            traveller.clear = 0.0;
            traveller.go(Movement::default(), ELAPSED);
            assert_eq!(traveller.system.star.location, star.location);
            // From the side that the star is on.
            let planet = traveller.system.bodies[0];
            while length(traveller.way(planet.location)) > 1.5 * planet.terrain.globe().radius {
                traveller.face(traveller.way(planet.location));
                traveller.pace = Pace::of(2.0 * length(traveller.way(planet.location)));
                traveller.go(AHEAD, ELAPSED);
            }
            assert_eq!(traveller.now, 0);
        }
    }

    #[test]
    fn nothing_turns_around_where_another_body_becomes_the_closest() {
        let system = System::some();
        for start in 0..system.bodies.len() {
            for (index, above) in system.bodies.iter().enumerate() {
                if index == start || (start + index) % 5 != 0 {
                    continue;
                }
                let mut traveller = new(system.clone());
                traveller.stand(start, above.location);
                let (mut last, mut changes) = ((Vector::default(), false), 0);
                // Up through the whole system in 30 seconds, the faster the further out.
                for _ in 0..(30.0 / ELAPSED) as u32 {
                    traveller.pace = Pace::of(10.0 + 1.2 * traveller.height());
                    let (moved, is_new) = traveller.step(RISE);
                    let moved = unit(moved);
                    let turn = dot(moved, last.0);
                    assert!(!last.1 || turn > 0.9999, "{start} to {index}: {turn}");
                    last = (moved, is_new);
                    changes += u32::from(is_new);
                }
                assert!(changes <= 8, "{start} to {index}: {changes}");
            }
        }
    }

    #[test]
    fn a_view_is_free_wherever_another_body_can_become_the_closest() {
        let system = System::some();
        for (index, body) in system.bodies.iter().enumerate() {
            let radius = body.terrain.globe().radius;
            for step in 0..200 {
                // Towards every other one, from the ground on.
                for other in &system.bodies {
                    let way = other.location.from(body.location);
                    let share = f64::from(step) / 200.0;
                    let position = way.map(|axis| axis * share);
                    if length(position) > radius && system.closest(index, position) != index {
                        let around = Surroundings::above(body.terrain, position);
                        assert_eq!(around.hold(length(position)), 0.0);
                    }
                }
            }
        }
    }

    #[test]
    fn a_camera_goes_around_the_universe_and_comes_to_rest() {
        let mut traveller = new(System::some());
        // From where nothing holds the view, and by so much that it is back where it was along any
        // axis that this follows.
        traveller.camera.position = START.map(|axis| axis * 1e8);
        let around = 2f64.powi(96);
        let way = traveller.camera.above.map(|axis| axis * around);
        let end = traveller.place().beside(way);
        const LONG: f32 = 100.0;
        traveller.pace = Pace::of(around / 8.0 / f64::from(LONG));
        for _ in 0..8 {
            traveller.go(RISE, LONG);
        }
        let way = length(traveller.place().from(end));
        assert!(way < 1e-6 * around, "{way}");
        traveller.go(Movement::default(), ELAPSED);
        let settled = traveller.camera;
        traveller.go(Movement::default(), ELAPSED);
        assert_eq!(traveller.camera, settled);
    }
}
