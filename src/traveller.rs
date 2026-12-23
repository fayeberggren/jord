//! The player's way through space.

use crate::{
    camera::{Camera, Movement, Surroundings},
    population::PARSEC,
    stars::{NEAR, Stars},
    terrain::Terrain,
    universe::{LEAD, Location, Sky, Star, System},
    vector::{Vector, dot, length, sum, unit},
    world::START,
};
use std::io;

/// Metres from a star beyond which there is nothing to fly to.
const FURTHEST: f64 = 1e27;
/// A fast way may lead e times as far at once after such a share of the time that it takes.
const GROWTH: f64 = 0.5;
/// How far a view may turn away from the star that the way leads to before it no longer does: the
/// cosine of 4 degrees. Among the star's bodies, it is that of 1 degree from where the camera looked
/// when it got there.
const HEADING: f64 = 0.997_564;
const HEADING_AMONG_BODIES: f64 = 0.999_848;

/// Seconds in which most of a change of the ground below the camera begins to count for its speed.
const EVENING: f64 = 1.0;

/// Where the way ahead leads.
#[derive(Clone, Copy)]
struct Course {
    star: Star,
    /// Where the camera looks, or looked when it got close to the star.
    view: Vector,
}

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
    /// What the player wants, and what the camera does, which follows from that smoothly.
    wanted: Movement,
    movement: Movement,
    /// The star that the way ahead leads to, if there is one. While `is_aiming`, the next one
    /// between the stars is for the view to say.
    course: Option<Course>,
    is_aiming: bool,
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
            wanted: Movement::default(),
            movement: Movement::default(),
            course: None,
            is_aiming: false,
            reach: 0.0,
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
    /// Moves for `elapsed` seconds the way that the player wants. Returns whether the camera's
    /// place is relative to another body now. O(BLOCK_EDGE + bodies), and O(stars) at the start of
    /// a way between stars, and while it is slow.
    pub fn go(&mut self, wanted: Movement, elapsed: f32) -> bool {
        if !(wanted.is_ahead() && self.wanted.is_ahead()) {
            self.course = None;
            self.is_aiming = wanted.is_ahead();
        }
        self.wanted = wanted;
        self.movement.follow(wanted, elapsed);
        let before = self.place();
        let is_new = self.advance(elapsed);
        self.speed = length(self.place().from(before)) / f64::from(elapsed).max(1e-6);
        is_new
    }
    /// What [`Self::go`] does with the movement as it is.
    fn advance(&mut self, elapsed: f32) -> bool {
        let mut around = self.even_surroundings(f64::from(elapsed));
        let place = self.camera.position;
        let is_far_out = around.reach > NEAR;
        if self.movement.is_still() {
            self.reach = 0.0;
        } else if is_far_out {
            self.steer(f64::from(elapsed), around.reach);
            around.reach = self.reach;
        } else {
            self.reach = around.reach;
            self.is_aiming = self.wanted.is_ahead();
            // Another body that is in the way comes first.
            let is_free = around.hold(length(place)) == 0.0;
            let ahead = self.camera.ahead;
            let is_kept = |course: &Course| dot(course.view, ahead) > HEADING_AMONG_BODIES;
            self.course = self.course.filter(|course| is_free && is_kept(course));
        }
        let way = |course: Course| unit(course.star.location.from(self.place()));
        around.course = self.course.map(way);
        self.camera.update(self.movement, elapsed, &around);
        if self.camera.position == place {
            return false;
        }
        self.stay_around_the_star();
        if is_far_out && let Some(star) = self.arrival() {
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
    /// Finds out where a way between stars leads, and how far at once, when the closest body is
    /// `clearance` metres away. That gets more and more, up to what suits the galaxy there, and
    /// ends at the star that the player means. Any other star passes by, and changes nothing, so
    /// the speed is as even as the galaxy. O(1), and O(stars) at the start.
    fn steer(&mut self, elapsed: f64, clearance: f64) {
        let (place, view) = (self.place(), self.camera.ahead);
        if std::mem::take(&mut self.is_aiming) {
            let meant = self.stars.aim(place, view);
            self.course = meant.map(|star| Course { star, view });
        }
        let way = |star: &Star| star.location.from(place);
        self.course = (self.course)
            .filter(|course| dot(unit(way(&course.star)), view) > HEADING)
            .map(|course| Course { view, ..course });
        if self.reach == 0.0 {
            // Any way begins as if it led to the nearest thing.
            let nearest = self.stars.nearest(place);
            self.reach = nearest.map_or(clearance, |star| length(way(&star)).min(clearance));
        }
        if !self.wanted.is_still() {
            self.reach *= (elapsed / (GROWTH * self.movement.seconds())).exp();
        }
        let end = |course: Course| length(way(&course.star)) - course.star.radius;
        let most = self.stars.reach(place);
        self.reach = self
            .reach
            .min(self.course.map_or(most, |course| most.min(end(course))));
    }
    /// The star that the camera has come close to, if that is another one now. O(1), and O(stars)
    /// on a slow way that leads to no star.
    fn arrival(&self) -> Option<Star> {
        let place = self.place();
        let star = match self.course {
            Some(course) => course.star,
            None if self.reach < PARSEC => self.stars.nearest(place)?,
            None => return None,
        };
        let [distance, last] =
            [star, self.system.star].map(|star| length(star.location.from(place)));
        (distance < NEAR.min(LEAD * last)).then_some(star)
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
    use crate::vector::cross;

    const ELAPSED: f32 = 1.0 / 16.0;
    const SPRINT: Movement = Movement {
        rightward: 0.0,
        upward: 0.0,
        forward: 1.0,
        roll: 0.0,
        sprint: 1.0,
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
                while seconds < 5.0 {
                    let is_rising = seconds < 4.0;
                    traveller.step(if is_rising { RISE } else { Movement::default() });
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
        for star in seen.iter().step_by(60_000) {
            traveller.system = System::home();
            (traveller.now, traveller.camera) = (0, start);
            traveller.camera.position = START.map(|axis| axis * 1e8);
            traveller.face(traveller.way(star.location));
            // The next step with W down is a new way.
            traveller.go(Movement::default(), ELAPSED);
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
            traveller.go(Movement::default(), ELAPSED);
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
    fn a_way_to_a_star_ends_there_even_if_the_view_is_a_little_off() {
        let mut traveller = new(System::home());
        traveller.stars.complete(traveller.place());
        let place = traveller.place();
        let up = traveller.camera.up();
        let light = |star: &Star| star.light(length(star.location.from(place)));
        let seen = traveller.stars.seen_from(place);
        let star = (seen.into_iter())
            .filter(|star| dot(unit(traveller.way(star.location)), up) > 0.7)
            .max_by(|a, b| light(a).total_cmp(&light(b)))
            .unwrap();
        // Two degrees beside it.
        let aside = unit(cross(up, traveller.way(star.location)));
        let ahead = unit(traveller.way(star.location));
        traveller.face(sum([(1.0, ahead), (0.035, aside)]));
        for _ in 0..(90.0 / ELAPSED) as u32 {
            traveller.go(SPRINT, ELAPSED);
        }
        assert_eq!(traveller.system.star.location, star.location);
        assert!(length(traveller.way(star.location)) < 1.01 * star.radius);
    }

    #[test]
    fn a_way_among_the_stars_that_leads_to_none_of_them_is_steady() {
        let mut traveller = new(System::home());
        traveller.camera.position = START.map(|axis| axis * 1e8);
        traveller.stars.complete(traveller.place());
        // Between the stars, the view decides, and then says something else.
        while traveller.reach < 2.0 * NEAR {
            traveller.go(SPRINT, ELAPSED);
        }
        traveller.camera.turn_right(0.2);
        // As a part of what the place allows, which grows outside the disc of the galaxy.
        let mut last = 0.0;
        for step in 0..(20.0 / ELAPSED) as u32 {
            let allowed = traveller.stars.reach(traveller.place());
            let (moved, _) = traveller.step(SPRINT);
            let speed = length(moved) / f64::from(ELAPSED) / allowed;
            if f64::from(step) * f64::from(ELAPSED) > 10.0 {
                assert!((speed / last - 1.0).abs() < 0.001, "{step}: {speed} {last}");
            }
            last = speed;
        }
        assert!(traveller.course.is_none());
        assert!((0.9..1.1).contains(&last), "{last}");
    }

    #[test]
    fn the_speed_never_jumps_on_the_way_from_the_ground_to_another_star() {
        const SHORT: f32 = 1.0 / 64.0;
        let mut traveller = new(System::home());
        traveller.stars.complete(traveller.place());
        // One that is high in the sky, so that W leads up to it.
        let up = traveller.camera.up();
        let seen = traveller.stars.seen_from(traveller.place());
        let star = (seen.iter())
            .find(|star| dot(unit(traveller.way(star.location)), up) > 0.8)
            .unwrap();
        traveller.face(traveller.way(star.location));
        let (mut last, mut seconds) = (0.0, 0.0);
        while traveller.system.star.location != star.location
            || traveller.surroundings().reach > 0.1 * NEAR
        {
            let before = traveller.place();
            traveller.go(SPRINT, SHORT);
            let speed = length(traveller.place().from(before)) / f64::from(SHORT);
            // In parts of itself for each second, but for the first moments.
            let change = (speed.max(10.0) / f64::max(last, 10.0)).ln() / f64::from(SHORT);
            assert!(change.abs() < 6.0, "{seconds} s: {last:e} {speed:e}");
            last = speed;
            seconds += SHORT;
            assert!(seconds < 120.0);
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
