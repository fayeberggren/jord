//! The player's way through space.

use crate::{
    camera::{Camera, Movement, Surroundings},
    population::PARSEC,
    stars::{NEAR, Stars},
    terrain::Terrain,
    universe::{LEAD, Location, Sky, Star, System},
    vector::{Vector, length, sum, unit},
    world::START,
};
use std::io;

/// Metres from a star beyond which there is nothing to fly to.
const FURTHEST: f64 = 1e27;
/// A fast way may lead e times as far at once after such a share of the time that it takes.
const GROWTH: f64 = 0.5;
/// Where less far is right all of a sudden, it leads e times less far after such a share of that
/// time, or of a second if that is less.
const DECLINE: f64 = 1.0 / 12.0;

/// Seconds in which most of a change of the ground below the camera begins to count for its speed.
const EVENING: f64 = 1.0;

/// A camera among stars and the bodies around them.
pub struct Traveller {
    /// The star that is the closest one, and what belongs to it. Between stars, it is the last one
    /// that was.
    system: System,
    /// The body that the camera's place is relative to.
    now: usize,
    pub camera: Camera,
    /// How far from the body's centre the ground below the camera has been over the last moments,
    /// in metres.
    ground: f64,
    stars: Stars,
    /// How far the way that the camera is on leads at once, or 0 while it stands.
    reach: f64,
    /// Of the camera, in metres per second.
    speed: f64,
    /// Where the camera was in the last image, and whether stars moved in it.
    seen: (Location, bool),
}
impl Traveller {
    /// Two metres above the ground of the first body, looking slightly down. `notify` runs on
    /// another thread whenever there are other stars to be seen.
    pub fn new(system: System, notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        let ground = system.bodies[0].terrain.ground(START);
        Ok(Self {
            system,
            now: 0,
            camera: Camera::new(START, ground + 2.0, f64::to_radians(-15.0)),
            ground,
            stars: Stars::new(System::home().star, notify)?,
            reach: 0.0,
            speed: 0.0,
            seen: (Location::default(), false),
        })
    }
    /// That of the body which the camera's place is relative to.
    pub fn terrain(&self) -> Terrain {
        self.system.bodies[self.now].terrain
    }
    /// What there is to be seen in the next image, in which stars show how far they have moved
    /// since the one before. O(bodies).
    pub fn sky(&mut self) -> Sky {
        /// Metres that are too few to be seen between stars.
        const LEAST: f64 = 1e-6 * PARSEC;
        let mut sky = (self.system).sky(self.now, self.camera.position, &self.stars);
        let motion = sky.stars.place.from(self.seen.0);
        let is_moving = length(motion) > LEAST && self.seen.0 != Location::default();
        if is_moving {
            sky.stars.motion = motion;
        }
        self.seen = (sky.stars.place, is_moving);
        sky
    }
    /// Whether stars moved in the last image, which is no longer right once the camera stands.
    pub fn is_blurred(&self) -> bool {
        self.seen.1
    }
    /// Keeps the stars right for where the camera is. Returns whether there are other ones to be
    /// seen now. O(1).
    pub fn update_stars(&mut self) -> bool {
        self.stars.follow(self.place(), self.speed)
    }
    fn place(&self) -> Location {
        self.system.place(self.now, self.camera.position)
    }
    /// O(BLOCK_EDGE + bodies).
    fn surroundings(&self) -> Surroundings {
        let around = Surroundings::above(self.terrain(), self.camera.position);
        let clearance = self.system.clearance(self.now, self.camera.position);
        Surroundings {
            reach: around.reach.min(clearance),
            ..around
        }
    }

    /// The same, but the reach follows hills that pass below only slowly, or they would shake
    /// the speed. O(BLOCK_EDGE + bodies).
    fn even_surroundings(&mut self, elapsed: f64) -> Surroundings {
        let around = self.surroundings();
        self.ground += (around.ground - self.ground) * (1.0 - (-elapsed / EVENING).exp());
        let distance = length(self.camera.position);
        // In the ground, there is none.
        let reach = if distance > around.ground {
            (distance - self.ground).max(0.0)
        } else {
            0.0
        };
        let others = self.system.clearance(self.now, self.camera.position);
        Surroundings {
            reach: reach.min(others),
            ..around
        }
    }

    /// Turns the view by counts of the mouse. O(BLOCK_EDGE + bodies).
    pub fn look(&mut self, right: f32, up: f32) {
        if right != 0.0 || up != 0.0 {
            let around = self.surroundings();
            self.camera.look(right, up, &around);
        }
    }
    /// Moves for `elapsed` seconds. Returns whether the camera's place is relative to another body
    /// now. O(BLOCK_EDGE + bodies), and O(stars) far away from any body.
    pub fn go(&mut self, movement: Movement, elapsed: f32) -> bool {
        let before = self.place();
        let is_new = self.advance(movement, elapsed);
        self.speed = length(self.place().from(before)) / f64::from(elapsed).max(1e-6);
        is_new
    }
    /// What [`Self::go`] does, but for the speed.
    fn advance(&mut self, movement: Movement, elapsed: f32) -> bool {
        let mut around = self.even_surroundings(f64::from(elapsed));
        let place = self.camera.position;
        let way = self.camera.way(movement, &around);
        let mut close = None;
        if length(way) < 1e-6 {
            self.reach = 0.0;
        } else if around.reach <= NEAR {
            self.reach = around.reach;
        } else {
            let elapsed = f64::from(elapsed);
            close = self.go_faster(unit(way), elapsed, movement.seconds(), around.reach);
            around.reach = self.reach;
        }
        self.camera.update(movement, elapsed, &around);
        if self.camera.position == place {
            return false;
        }
        self.stay_around_the_star();
        if let Some(star) = close {
            self.enter(System::of(star));
            return true;
        }
        let before = self.system.bodies[self.now];
        let next = self.system.closest(self.now, self.camera.position);
        if next == self.now {
            return false;
        }
        let way = before.location.from(self.system.bodies[next].location);
        self.camera.position = sum([(1.0, self.camera.position), (1.0, way)]);
        self.now = next;
        self.ground = self.surroundings().ground;
        true
    }
    /// Finds out how far a way in some direction may lead at once that takes some `seconds`, when
    /// the closest body is `clearance` metres away. Returns the star next to which the camera is,
    /// if it is another one. O(stars).
    fn go_faster(
        &mut self,
        direction: Vector,
        elapsed: f64,
        seconds: f64,
        clearance: f64,
    ) -> Option<Star> {
        let ahead = self.stars.ahead(self.place(), direction);
        let bodies = (self.system).reach(self.now, self.camera.position, direction);
        let most = ahead.reach.min(bodies);
        // Any way begins as if it led to the nearest thing.
        let faster = (self.reach * (elapsed / (GROWTH * seconds)).exp())
            .max(clearance.min(ahead.nearest))
            .min(most);
        self.reach = faster.max(self.reach * (-elapsed / (DECLINE * seconds.min(1.0))).exp());
        let star = self.system.star;
        let distance = length((self.system).way(self.now, self.camera.position, star.location));
        (ahead.close).filter(|_| ahead.nearest < LEAD * distance)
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
        self.ground = self.surroundings().ground;
    }
    /// There is nothing to be seen inside of it, nor far away from it.
    fn stay_around_the_star(&mut self) {
        let star = self.system.star;
        let way = (self.system).way(self.now, self.camera.position, star.location);
        let distance = length(way);
        let allowed = distance.clamp(1.001 * star.radius, FURTHEST);
        if allowed != distance {
            let share = 1.0 - allowed / distance;
            self.camera.position = sum([(1.0, self.camera.position), (share, way)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::{cross, dot};

    const ELAPSED: f32 = 1.0 / 16.0;
    const SPRINT: Movement = Movement {
        rightward: 0.0,
        upward: 0.0,
        forward: 1.0,
        roll: 0.0,
        sprinting: true,
        haste: 0.0,
    };

    const RISE: Movement = Movement {
        upward: 1.0,
        forward: 0.0,
        ..SPRINT
    };

    fn new(system: System) -> Traveller {
        Traveller::new(system, || {}).unwrap()
    }
    impl Traveller {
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
            self.ground = self.surroundings().ground;
        }
        /// Moves on, and returns the way that this has led, and whether the body has changed.
        fn step(&mut self, movement: Movement) -> (Vector, bool) {
            let star = self.system.star.location;
            let before = self.way(star);
            let is_new = self.go(movement, ELAPSED);
            (sum([(1.0, before), (-1.0, self.way(star))]), is_new)
        }
    }

    /// Whether some ball stands in front of what is that far ahead, or so close to the way there that
    /// it makes it slow.
    fn is_hidden(traveller: &Traveller, distance: f64) -> bool {
        let (system, ahead) = (&traveller.system, traveller.camera.ahead);
        let bodies = system.bodies.iter();
        bodies
            .map(|body| (body.location, body.terrain.globe().radius))
            .chain([(system.star.location, system.star.radius)])
            .any(|(location, radius)| {
                let way = traveller.way(location);
                let along = dot(way, ahead);
                let beside = length(sum([(1.0, way), (-along, ahead)]));
                along > 0.0 && along + 2.0 * radius < distance && beside < 1.5 * radius
            })
    }

    #[test]
    fn a_sprint_leads_from_one_body_to_another_in_sight_in_little_more_than_a_minute() {
        let system = System::home();
        let mut hidden = 0;
        for start in 0..system.bodies.len() {
            for (index, body) in system.bodies.iter().enumerate() {
                if index == start || (start + index) % 5 != 0 {
                    continue;
                }
                let mut traveller = new(system.clone());
                traveller.stand(start, body.location);
                // W is level close to the ground.
                let mut seconds = 0.0;
                while seconds < 4.0 {
                    traveller.step(RISE);
                    seconds += ELAPSED;
                }
                // Looking there once is enough.
                traveller.face(traveller.way(body.location));
                if is_hidden(&traveller, length(traveller.way(body.location))) {
                    hidden += 1;
                    continue;
                }
                while traveller.now != index || traveller.surroundings().reach > 20.0 {
                    let ahead = traveller.camera.ahead;
                    let (moved, _) = traveller.step(SPRINT);
                    // The camera is still where it was among the bodies.
                    assert!(dot(moved, ahead) > 0.0);
                    seconds += ELAPSED;
                    assert!(seconds < 75.0, "{start} to {index}");
                }
            }
        }
        assert!(hidden <= 4, "{hidden}");
    }

    #[test]
    fn a_sprint_leads_to_any_star_in_sight_and_on_to_its_planets() {
        let mut traveller = new(System::home());
        let start = traveller.camera;
        traveller.stars.complete(traveller.place());
        let seen = traveller.stars.seen_from(traveller.place());
        for star in seen.iter().step_by(8000) {
            traveller.system = System::home();
            (traveller.now, traveller.camera) = (0, start);
            traveller.camera.position = START.map(|axis| axis * 1e8);
            traveller.face(traveller.way(star.location));
            let parsecs = (length(traveller.way(star.location)) / PARSEC) as f32;
            let mut seconds = 0.0;
            while traveller.system.star.location != star.location {
                traveller.stars.complete(traveller.place());
                traveller.go(SPRINT, ELAPSED);
                seconds += ELAPSED;
                assert!(seconds < 35.0 + parsecs / 25.0, "{star:?}");
            }
            let planet = traveller.system.bodies[0].location;
            let there = seconds;
            traveller.face(traveller.way(planet));
            if is_hidden(&traveller, length(traveller.way(planet))) {
                continue;
            }
            while traveller.now != 0 || traveller.surroundings().reach > 20.0 {
                traveller.go(SPRINT, ELAPSED);
                seconds += ELAPSED;
                assert!(seconds < there + 45.0, "{star:?}");
            }
        }
    }

    #[test]
    fn nothing_turns_around_where_another_body_becomes_the_closest() {
        let system = System::home();
        for start in 0..system.bodies.len() {
            for (index, above) in system.bodies.iter().enumerate() {
                if index == start || (start + index) % 5 != 0 {
                    continue;
                }
                let mut traveller = new(system.clone());
                traveller.stand(start, above.location);
                let (mut last, mut changes) = ((Vector::default(), false), 0);
                for _ in 0..(60.0 / ELAPSED) as u32 {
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
        let system = System::home();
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
    fn a_camera_stays_around_the_star_and_comes_to_rest_there() {
        let mut traveller = new(System::home());
        let star = traveller.system.star;
        traveller.camera.position = [0.0, 1e9, 0.0];
        for (sign, distance) in [(1.0, 1.001 * star.radius), (-1.0, FURTHEST)] {
            let way = traveller.way(star.location);
            traveller.face(way.map(|axis| axis * sign));
            for _ in 0..(60.0 / ELAPSED) as u32 {
                traveller.go(SPRINT, ELAPSED);
            }
            let left = length(traveller.way(star.location));
            assert!((left / distance - 1.0).abs() < 1e-3, "{left:e}");
            for _ in 0..(3.0 / ELAPSED) as u32 {
                traveller.go(Movement::default(), ELAPSED);
            }
            let settled = traveller.camera;
            traveller.go(Movement::default(), ELAPSED);
            assert_eq!(traveller.camera, settled);
        }
    }

    #[test]
    fn hills_that_pass_quickly_do_not_shake_the_speed() {
        // One kilometre up and eight times as fast as usual, four broad hills pass each second.
        let mut traveller = new(System::home());
        let height = traveller.terrain().globe().radius + 1000.0;
        traveller.camera = Camera::new(START, height, 0.0);
        let movement = Movement {
            haste: 3.0,
            ..SPRINT
        };
        let mut speeds = Vec::new();
        for step in 0..(6.0 / ELAPSED) as u32 {
            let (moved, _) = traveller.step(movement);
            if f64::from(step) * f64::from(ELAPSED) > 2.0 {
                speeds.push(length(moved));
            }
        }
        let mean = speeds.iter().sum::<f64>() / speeds.len() as f64;
        for speed in speeds {
            assert!((speed / mean - 1.0).abs() < 0.1, "{speed} {mean}");
        }
    }
}
