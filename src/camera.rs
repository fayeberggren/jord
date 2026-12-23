//! Where the player looks from, and how input moves that.

use crate::{
    terrain::Terrain,
    vector::{Vector, about, cross, dot, length, sum, turned, unit},
};
use std::f64::consts::{FRAC_PI_2, PI};

/// Metres per second, and seconds that it takes to go as far as the surroundings allow for: the
/// faster of the two counts. The time makes any way through space short, and slows down on
/// arrival.
struct Pace {
    speed: f64,
    seconds: f64,
    /// Vertical field of view in degrees.
    fov: f32,
}
const WALK: Pace = Pace {
    speed: 2.5,
    seconds: 4.0,
    fov: 85.0,
};
const SPRINT: Pace = Pace {
    speed: 6.0,
    seconds: 1.0,
    fov: 90.0,
};
/// Radians that the view turns for each count of the mouse: as much as in Minecraft at a
/// sensitivity of 57 %.
const SENSITIVITY: f64 = {
    const BASE: f64 = 0.57 / 2.0 * 0.6 + 0.2;
    (BASE * BASE * BASE * 8.0 * 0.15f64).to_radians()
};
/// Close to a body, the view never turns to where up and down have no direction.
const STEEPEST: f64 = 89.0 * PI / 180.0;
/// Radians per second at most, for a player who rolls and for a body that turns the view upright.
const ROLLING: f64 = PI / 3.0;
/// Metres above the ground up to which the way ahead never leads down, and from which on it leads
/// where the camera looks.
const LEVEL: [f64; 2] = [8.0, 32.0];
/// Radians above what is level up to which it does not lead up there either, and from which on it
/// leads where the camera looks.
const RISE: [f64; 2] = [10.0 * PI / 180.0, 25.0 * PI / 180.0];
/// Radians from the horizon up to which looking there means to fly around a body, and from which
/// on the way ahead leads exactly where the camera looks.
const AIM: [f64; 2] = [5.0 * PI / 180.0, 15.0 * PI / 180.0];

/// Which way the player wants to go, or how much of that has come about yet: each part from -1 to
/// 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Movement {
    pub rightward: f32,
    pub upward: f32,
    pub forward: f32,
    /// Leaning to the right.
    pub roll: f32,
    /// From 0 for normal movement to 1 for a sprint.
    pub sprint: f32,
    /// How many times to double the usual speed. Below 0, it is halved that often.
    pub haste: f32,
}
impl Movement {
    /// Comes closer to what the player `wanted` for some `elapsed` seconds, so that nothing starts,
    /// stops, or turns all at once.
    pub fn follow(&mut self, wanted: Self, elapsed: f32) {
        /// Seconds in which most of a change comes about.
        const EASING: f32 = 0.12;
        /// What is left of a change that nobody can see.
        const NOTHING: f32 = 1e-3;
        if self.is_still() {
            (self.sprint, self.haste) = (wanted.sprint, wanted.haste);
        }
        let share = 1.0 - (-elapsed / EASING).exp();
        for (now, wanted) in [
            (&mut self.rightward, wanted.rightward),
            (&mut self.upward, wanted.upward),
            (&mut self.forward, wanted.forward),
            (&mut self.roll, wanted.roll),
            (&mut self.sprint, wanted.sprint),
            (&mut self.haste, wanted.haste),
        ] {
            *now += (wanted - *now) * share;
            if (wanted - *now).abs() < NOTHING {
                *now = wanted;
            }
        }
    }
    /// Whether it leads nowhere.
    pub fn is_still(&self) -> bool {
        [self.rightward, self.upward, self.forward] == [0.0; 3]
    }
    /// Whether it leads ahead and nowhere else.
    pub fn is_ahead(&self) -> bool {
        self.forward > 0.0 && [self.rightward, self.upward] == [0.0; 2]
    }
    fn pace(&self) -> Pace {
        let sprint = f64::from(self.sprint);
        // Halfway between the two is as many times faster than one as it is slower than the other.
        let between = |walk: f64, run: f64| walk * (run / walk).powf(sprint);
        Pace {
            speed: between(WALK.speed, SPRINT.speed),
            seconds: between(WALK.seconds, SPRINT.seconds),
            fov: WALK.fov + (SPRINT.fov - WALK.fov) * self.sprint,
        }
    }
    /// How many times as fast as usual it is.
    fn factor(&self) -> f64 {
        f64::from(self.haste).exp2()
    }
    /// How long it takes to go as far as the surroundings allow for.
    pub fn seconds(&self) -> f64 {
        self.pace().seconds / self.factor()
    }
}

/// What a camera's way depends on besides the player: the body that it is relative to, and how
/// much space there is. All in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surroundings {
    /// Of the body at sea level.
    pub radius: f64,
    /// How close to its centre the camera can get.
    pub core: f64,
    /// How far from its centre the ground above or below the camera is.
    pub ground: f64,
    /// How far a fast way may lead at once: to the closest surface, or further through empty
    /// space. It is 0 below the ground, so that nobody gets deep into it by accident.
    pub reach: f64,
    /// The direction that the way ahead leads in, if it is not for the view to say.
    pub course: Option<Vector>,
}
impl Surroundings {
    /// At some place around a body with nothing else near. O(BLOCK_EDGE).
    pub fn above(terrain: Terrain, position: Vector) -> Self {
        let distance = length(position);
        let ground = terrain.ground(position.map(|axis| axis / distance));
        Self {
            radius: terrain.globe().radius,
            core: terrain.globe().core(),
            ground,
            reach: (distance - ground).max(0.0),
            course: None,
        }
    }
    /// How much of the way up is the body's, from 0 to 1, at some distance from its centre. At 1,
    /// the view stays upright, and at 0, up is what is above in the image. That has to be so before
    /// another body can become the closest one, or up would turn around there.
    pub fn hold(&self, distance: f64) -> f64 {
        let ends = [0.2 * self.radius + 10.0, 0.5 * self.radius + 40.0];
        1.0 - smoothstep(ends, distance - self.radius)
    }
    /// How much of its lean a view keeps at some distance from the body's centre, from 0 to 1. On
    /// the way to the body, that gets less with every metre, and all of it is gone before the body
    /// holds the view upright.
    fn lean(&self, distance: f64) -> f64 {
        let ends = [0.2 * self.radius + 10.0, 1.5 * self.radius + 100.0];
        smoothstep(ends.map(f64::ln), (distance - self.radius).max(1.0).ln())
    }
    /// How much of the way ahead is level for a view that leads up by `pitch`, in radians: all of
    /// it close to the ground unless the camera looks up, and further up if it looks to the
    /// horizon. In space, it leads where the camera looks.
    fn levelness(&self, distance: f64, pitch: f64) -> f64 {
        let close = 1.0 - smoothstep(LEVEL, distance - self.ground);
        let height = distance - self.radius;
        let low = 1.0 - smoothstep([0.03, 0.1].map(|share| share * self.radius + 30.0), height);
        // From high up, the horizon is lower than what is level. All between them counts.
        let horizon = -(self.radius / distance).min(1.0).acos();
        let beside = pitch.max(horizon - pitch);
        let around = low * self.hold(distance) * (1.0 - smoothstep(AIM, beside));
        around.max(close * (1.0 - smoothstep(RISE, pitch)))
    }
}
/// From 0 at the first end to 1 at the other.
fn smoothstep([begin, end]: [f64; 2], x: f64) -> f64 {
    let share = ((x - begin) / (end - begin)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}
/// A direction between two others, or the first where they are opposites.
fn between(a: Vector, b: Vector, share: f64) -> Vector {
    let mixed = sum([(1.0 - share, a), (share, b)]);
    if length(mixed) > 0.1 { unit(mixed) } else { a }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// From the centre of a body, in metres.
    pub position: Vector,
    /// Where it looks, and which way is up in the image: at right angles, and of length one.
    pub ahead: Vector,
    pub above: Vector,
    /// Vertical, in degrees.
    pub fov: f32,
}
impl Camera {
    /// Faces north at a `distance` in metres from a body's centre in the direction `up`, which has
    /// length one. The view leads up by `pitch`, in radians.
    pub fn new(up: Vector, distance: f64, pitch: f64) -> Self {
        // At the poles, any direction is as good as another.
        let north = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
            .map(|north| beside(north, up))
            .into_iter()
            .find(|north| length(*north) > 1e-6)
            .expect("no direction is parallel to both");
        let mut camera = Self {
            position: up.map(|axis| axis * distance),
            ahead: unit(north),
            above: up,
            fov: WALK.fov,
        };
        camera.tilt(pitch);
        camera
    }
    /// Away from the body's centre, with length one.
    pub fn up(&self) -> Vector {
        unit(self.position)
    }
    /// To the right in the image, with length one.
    pub fn right(&self) -> Vector {
        cross(self.above, self.ahead)
    }
    /// Half as high as the image is one metre away.
    pub fn half_height(&self) -> f32 {
        (self.fov.to_radians() * 0.5).tan()
    }
    /// Where the camera faces if it looks neither up nor down there, with length one.
    pub fn heading(&self) -> Vector {
        let up = self.up();
        let level = beside(self.ahead, up);
        if length(level) > 1e-6 {
            return unit(level);
        }
        let side = -dot(self.ahead, up).signum();
        unit(beside(self.above, up).map(|axis| axis * side))
    }
    /// How far the view leads up there, in radians.
    pub fn pitch(&self) -> f64 {
        dot(self.ahead, self.up()).clamp(-1.0, 1.0).asin()
    }

    /// Where a movement leads: to the right and up, and ahead.
    fn ways(&self, m: Movement, around: &Surroundings) -> [Vector; 2] {
        let distance = length(self.position);
        let [rightward, upward, forward] = [m.rightward, m.upward, m.forward].map(f64::from);
        let hold = around.hold(distance);
        let aside = sum([
            (rightward, self.right()),
            (upward, between(self.above, self.up(), hold)),
        ]);
        let ahead = around.course.unwrap_or_else(|| {
            let levelness = around.levelness(distance, self.pitch());
            between(self.ahead, self.heading(), levelness)
        });
        [aside, ahead.map(|axis| axis * forward)]
    }
    /// Moves and turns for `elapsed` seconds.
    pub fn update(&mut self, m: Movement, elapsed: f32, around: &Surroundings) {
        let pace = m.pace();
        let seconds = f64::from(elapsed);
        let [aside, ahead] = self.ways(m, around);
        let share = length(sum([(1.0, aside), (1.0, ahead)]));
        if share > 1e-6 {
            let distance = length(self.position);
            let hold = around.hold(distance);
            let levelness = around.levelness(distance, self.pitch());
            // However few frames there are, none leads as far as the closest surface.
            let share_of_reach = (seconds / m.seconds()).min(0.5);
            let metres = (pace.speed * m.factor() * seconds).max(around.reach * share_of_reach);
            // Two ways that nearly cancel each other out are slow, not one fast way to the side.
            let [aside, ahead] =
                [aside, ahead].map(|way| way.map(|axis| axis * metres / share.max(1.0)));
            self.go(aside, hold, hold, around.core);
            // Where the way ahead leads along the view, turning the view would bend it.
            self.go(ahead, levelness, hold * levelness, around.core);
            let [before, after] = [distance, length(self.position)].map(|at| around.lean(at));
            if after < before {
                self.lean_less(after / before);
            }
        }
        let hold = around.hold(length(self.position));
        let most = ROLLING * seconds;
        if m.roll != 0.0 && hold < 1.0 {
            self.turn(self.ahead, -f64::from(m.roll) * (1.0 - hold) * most);
        }
        if hold > 0.0 {
            self.right_itself(most, (1.0 - hold) * PI);
        }

        self.fov += (pace.fov - self.fov) * (1.0 - (-8.0 * elapsed).exp());
        // Come to rest, so that a still image needs no new frame.
        if (pace.fov - self.fov).abs() <= 1e-4 {
            self.fov = pace.fov;
        }
    }

    /// Goes some metres to the right, up, and ahead: level around the body, so that the way ends
    /// where it began after a whole turn, and no closer to its centre than `core`.
    pub fn walk(&mut self, [rightward, upward, forward]: [f64; 3], core: f64) {
        let (up, heading) = (self.up(), self.heading());
        let way = sum([
            (rightward, cross(up, heading)),
            (upward, up),
            (forward, heading),
        ]);
        self.go(way, 1.0, 1.0, core);
    }
    /// Goes a `way` in metres, but no closer to the body's centre than `core`. At a `levelness` of
    /// 1, what is level of it leads around the body, and at 0, all of it is straight. At a `hold`
    /// of 1, the view turns with the way up, and at 0, it stays.
    fn go(&mut self, way: Vector, levelness: f64, hold: f64, core: f64) {
        let (up, distance) = (self.up(), length(self.position));
        let level = beside(way, up);
        let along = length(level);
        let height = distance + dot(way, up);
        let mixed = |straight: f64, around: f64| straight + (around - straight) * levelness;
        let distance = mixed(height.hypot(along), height).max(core);
        if along == 0.0 {
            self.position = up.map(|axis| axis * distance);
            return;
        }
        let angle = mixed(along.atan2(height), along / length(self.position));
        let towards = |angle: f64| {
            let (sine, cosine) = angle.sin_cos();
            unit(sum([(cosine, up), (sine / along, level)]))
        };
        self.position = towards(angle).map(|axis| axis * distance);
        if hold > 0.0 {
            let next = towards(angle * hold);
            let [ahead, above] = [self.ahead, self.above].map(|way| turned(way, up, next));
            self.face(ahead, above);
        }
    }

    /// Turns the view by counts of the mouse.
    pub fn look(&mut self, right: f32, up: f32, around: &Surroundings) {
        let hold = around.hold(length(self.position));
        if right != 0.0 {
            let axis = between(self.above, self.up(), hold);
            self.turn(axis, f64::from(right) * SENSITIVITY);
        }
        let mut angle = f64::from(up) * SENSITIVITY;
        if hold > 0.0 {
            let pitch = self.pitch();
            let steepest = STEEPEST.max(pitch.abs());
            angle = (pitch + angle).clamp(-steepest, steepest) - pitch;
        }
        self.tilt(angle);
    }
    /// Turns to the right by an angle in radians, level with the ground.
    pub fn turn_right(&mut self, angle: f64) {
        self.turn(self.up(), angle);
    }
    /// Turns the view about an `axis` of length one: to the right if that leads up.
    fn turn(&mut self, axis: Vector, angle: f64) {
        // Turning by nothing must not change the last digits either.
        if angle != 0.0 {
            self.face(
                about(self.ahead, axis, angle),
                about(self.above, axis, angle),
            );
        }
    }
    /// Turns the view up by an angle in radians.
    fn tilt(&mut self, angle: f64) {
        if angle != 0.0 {
            let (sine, cosine) = angle.sin_cos();
            self.face(
                sum([(cosine, self.ahead), (sine, self.above)]),
                sum([(cosine, self.above), (-sine, self.ahead)]),
            );
        }
    }
    /// Looks `ahead`, with an image that is upright as seen from `above`.
    fn face(&mut self, ahead: Vector, above: Vector) {
        self.ahead = unit(ahead);
        self.above = unit(beside(above, self.ahead));
    }
    /// Radians by which the image has to turn to the right to be upright.
    fn roll(&self) -> f64 {
        let upright = beside(self.up(), self.ahead);
        dot(cross(self.above, upright), self.ahead).atan2(dot(self.above, upright))
    }
    /// Leaves only that part of how far the view leans.
    fn lean_less(&mut self, left: f64) {
        /// Radians of the pitch between which a roll, which keeps what the camera looks at in the
        /// middle, becomes a turn. Looking down more steeply, a small turn does what would take a
        /// roll halfway around.
        const STEEP: [f64; 2] = [PI / 3.0, 4.0 * PI / 9.0];
        let turning = smoothstep(STEEP, self.pitch().abs());
        self.turn(self.ahead, (1.0 - left) * (1.0 - turning) * self.roll());
        let (up, right) = (self.up(), self.right());
        let level = beside(right, up);
        if turning > 0.0 && length(level) > 0.1 {
            let next = between(right, unit(level), (1.0 - left) * turning);
            let [ahead, above] = [self.ahead, self.above].map(|way| turned(way, right, next));
            self.face(ahead, above);
        }
        // Upside down, the view has gone past straight down, or up.
        if dot(self.above, up) < 0.0 {
            let pitch = self.pitch();
            let beyond = (FRAC_PI_2 - pitch.abs()) * -pitch.signum();
            self.tilt((1.0 - left) * turning * beyond);
        }
    }
    /// Turns by an angle of at most `most` to where the view leans by no more than `lean` and is no
    /// steeper than [`STEEPEST`].
    fn right_itself(&mut self, most: f64, lean: f64) {
        /// Looking up or down this steeply, there is no telling a roll from a turn.
        const STEEP: f64 = FRAC_PI_2 - 0.1;
        const NOTHING: f64 = 1e-9;
        let (up, pitch) = (self.up(), self.pitch());
        let roll = self.roll();
        let excess = roll.abs() - lean;
        let is_too_steep = pitch.abs() > STEEPEST + NOTHING;
        if is_too_steep || pitch.abs() > STEEP && excess > 0.1 {
            // What is above in the image tells where the camera faces.
            let side = pitch.signum();
            let heading = unit(beside(self.above, up).map(|axis| axis * -side));
            let (sine, cosine) = (side * STEEPEST).sin_cos();
            let ahead = sum([(cosine, heading), (sine, up)]);
            let above = sum([(cosine, up), (-sine, heading)]);
            let angle = dot(ahead, self.ahead).clamp(-1.0, 1.0).acos();
            let share = (most / angle).min(1.0);
            self.face(
                between(self.ahead, ahead, share),
                between(self.above, above, share),
            );
        } else if excess > NOTHING {
            self.turn(self.ahead, excess.min(most).copysign(roll));
        }
    }
}
/// What is left of a vector without its part along an `axis` of length one.
fn beside(vector: Vector, axis: Vector) -> Vector {
    sum([(1.0, vector), (-dot(vector, axis), axis)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::EARTH_RADIUS;

    const ELAPSED: f32 = 1.0 / 64.0;
    const UP: Vector = [0.0, 1.0, 0.0];

    fn apart(a: Vector, b: Vector) -> f64 {
        length(sum([(1.0, a), (-1.0, b)]))
    }
    /// Over level ground at sea level, with nothing else near.
    fn above_sea(radius: f64, camera: &Camera) -> Surroundings {
        Surroundings {
            radius,
            core: 0.0,
            ground: radius,
            reach: (length(camera.position) - radius).max(0.0),
            course: None,
        }
    }
    /// Lets time pass, in seconds.
    fn pass(camera: &mut Camera, movement: Movement, seconds: f32, radius: f64) {
        for _ in 0..(seconds / ELAPSED).round() as u32 {
            camera.update(movement, ELAPSED, &above_sea(radius, camera));
            let [ahead, above] = [camera.ahead, camera.above].map(length);
            assert!((ahead - 1.0).abs() < 1e-12 && (above - 1.0).abs() < 1e-12);
            assert!(dot(camera.ahead, camera.above).abs() < 1e-12);
        }
    }
    /// Radians by which the image leans.
    fn roll(camera: &Camera) -> f64 {
        dot(camera.right(), camera.up()).abs().asin()
    }
    const FORWARD: Movement = Movement {
        rightward: 0.0,
        upward: 0.0,
        forward: 1.0,
        roll: 0.0,
        sprint: 0.0,
        haste: 0.0,
    };
    const SPRINTING: Movement = Movement {
        sprint: 1.0,
        ..FORWARD
    };

    fn somewhere() -> Camera {
        Camera::new(unit([0.3, 0.8, -0.4]), EARTH_RADIUS + 2.0, -0.5)
    }

    #[test]
    fn a_view_at_rest_comes_to_rest() {
        let mut camera = somewhere();
        camera.fov = 90.0;
        pass(&mut camera, Movement::default(), 1.5, EARTH_RADIUS);
        assert_eq!(camera.fov.to_bits(), 85.0f32.to_bits());
        let settled = camera;
        pass(&mut camera, Movement::default(), 1.0, EARTH_RADIUS);
        assert_eq!(camera, settled);
        camera.look(0.0, 0.0, &above_sea(EARTH_RADIUS, &camera));
        assert_eq!(camera, settled);
    }

    #[test]
    fn close_to_the_ground_every_direction_is_level_and_as_fast() {
        let diagonal = Movement {
            rightward: -1.0,
            upward: 1.0,
            forward: 1.0,
            roll: 1.0,
            sprint: 1.0,
            haste: 0.0,
        };
        let part = SPRINT.speed / f64::sqrt(3.0);
        // To the east, up, and to the north. Looking down does not lead down.
        for (turn, movement, expected) in [
            (0.0, Movement::default(), [0.0; 3]),
            (0.0, FORWARD, [0.0, 0.0, WALK.speed]),
            (90.0, FORWARD, [WALK.speed, 0.0, 0.0]),
            (0.0, diagonal, [-part, part, part]),
            (90.0, diagonal, [part; 3]),
            (180.0, diagonal, [part, part, -part]),
        ] {
            let mut camera = somewhere();
            let (north, up, start) = (camera.heading(), camera.up(), camera.position);
            camera.turn_right(f64::to_radians(turn));
            pass(&mut camera, movement, 1.0, EARTH_RADIUS);
            let moved = sum([(1.0, camera.position), (-1.0, start)]);
            let moved = [cross(up, north), up, north].map(|axis| dot(moved, axis));
            let error = apart(moved, expected);
            assert!(error < 1e-5, "{turn} {movement:?}: {moved:?}");
            assert!(roll(&camera) < 1e-8);
            assert!((camera.pitch() + 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn walking_straight_on_leads_around_the_planet() {
        let mut camera = Camera::new(unit([0.3, 0.8, -0.4]), 500.0, -0.3);
        camera.turn_right(1.0);
        let start = camera;
        let steps = 10_000;
        let around = 2.0 * PI * 500.0;
        for step in 1..=steps {
            camera.walk([0.0, 0.0, around / f64::from(steps)], 0.0);
            if step == steps / 2 {
                assert!(apart(camera.position, start.position.map(|axis| -axis)) < 1e-6);
            }
        }
        assert!(apart(camera.position, start.position) < 1e-6);
        assert!(apart(camera.ahead, start.ahead) < 1e-9);
        assert!(apart(camera.above, start.above) < 1e-9);
    }

    #[test]
    fn nothing_leads_into_the_core() {
        let mut camera = Camera::new(UP, 100.0, 0.0);
        camera.walk([3.0, -99.0, 4.0], 25.0);
        assert!((length(camera.position) - 25.0).abs() < 1e-9);
        assert!(dot(camera.ahead, camera.position).abs() < 1e-9);
    }

    #[test]
    fn the_view_stops_before_straight_up_and_down_on_a_body() {
        for (counts, pitch) in [(100_000.0, STEEPEST), (-200_000.0, -STEEPEST)] {
            let mut camera = somewhere();
            for _ in 0..2 {
                camera.look(counts, counts, &above_sea(EARTH_RADIUS, &camera));
                assert!((camera.pitch() - pitch).abs() < 1e-9);
                assert!(roll(&camera) < 1e-9);
            }
            // Nothing pulls it back from there.
            let steep = camera;
            pass(&mut camera, Movement::default(), 0.5, EARTH_RADIUS);
            assert_eq!(camera, steep);
        }
    }

    #[test]
    fn in_space_the_view_turns_all_the_way_and_w_leads_along_it() {
        let start = Camera::new(UP, 1000.0, 0.0);
        let mut camera = start;
        let quarter = (FRAC_PI_2 / SENSITIVITY) as f32;
        camera.look(0.0, 0.5 * quarter, &above_sea(100.0, &camera));
        let ahead = camera.ahead;
        pass(&mut camera, FORWARD, 1.0, 100.0);
        let way = unit(sum([(1.0, camera.position), (-1.0, start.position)]));
        assert!(apart(way, ahead) < 1e-9 && apart(camera.ahead, ahead) < 1e-9);
        for _ in 0..7 {
            camera.look(0.0, 0.5 * quarter, &above_sea(100.0, &camera));
        }
        assert!(apart(camera.ahead, start.ahead) < 1e-5);
        assert!(apart(camera.above, start.above) < 1e-5);
        // Leaning to the right moves what is above in the image to the right.
        let right = camera.right();
        let leaning = Movement {
            roll: 1.0,
            ..Default::default()
        };
        pass(&mut camera, leaning, 1.5, 100.0);
        assert!(apart(camera.above, right) < 1e-5);
    }

    #[test]
    fn a_way_past_a_body_is_straight() {
        let mut camera = Camera::new(UP, 1000.0, 0.0);
        let (start, way) = (camera, [300.0, -100.0, 700.0]);
        camera.go(way, 0.0, 0.0, 0.0);
        let expected = sum([(1.0, start.position), (1.0, way)]);
        assert!(apart(camera.position, expected) < 1e-9);
        assert_eq!(camera.ahead, start.ahead);
    }

    #[test]
    fn a_body_turns_an_arriving_view_upright() {
        // Straight down and up, and in every way in between, each leaning in every way.
        for pitch in (-6..=6).map(|step| f64::from(step) * PI / 12.0) {
            for lean in 0..8 {
                let mut camera = Camera::new(unit([0.3, 0.8, -0.4]), EARTH_RADIUS + 2.0, pitch);
                camera.turn(camera.ahead, f64::from(lean) * PI / 4.0 + 0.01);
                let mut before = camera;
                for _ in 0..(4.0 / ELAPSED) as u32 {
                    pass(&mut camera, Movement::default(), ELAPSED, EARTH_RADIUS);
                    let most = ROLLING * f64::from(ELAPSED) + 1e-9;
                    assert!(apart(camera.ahead, before.ahead) <= most);
                    assert!(apart(camera.above, before.above) <= most);
                    before = camera;
                }
                assert!(roll(&camera) < 1e-8, "{pitch} {lean}: {}", roll(&camera));
                assert!(dot(camera.above, camera.up()) > 0.0);
                assert!((camera.pitch() - pitch.clamp(-STEEPEST, STEEPEST)).abs() < 0.1);
                let settled = camera;
                pass(&mut camera, Movement::default(), 0.1, EARTH_RADIUS);
                assert_eq!(camera, settled);
            }
        }
    }

    #[test]
    fn a_view_comes_to_rest_at_any_height_and_never_goes_over_the_top() {
        // From where it stays upright to where it leans every way.
        for step in 0..=20 {
            let height = EARTH_RADIUS * (1.2 + 0.3 * f64::from(step) / 20.0) + 25.0;
            let mut camera = Camera::new(UP, height, 0.3);
            camera.turn(camera.ahead, 3.0);
            pass(&mut camera, Movement::default(), 4.0, EARTH_RADIUS);
            let settled = camera;
            pass(&mut camera, Movement::default(), 0.1, EARTH_RADIUS);
            assert_eq!(camera, settled, "{step}");
            let mut camera = Camera::new(UP, height, 0.3);
            camera.look(0.0, 100_000.0, &above_sea(EARTH_RADIUS, &camera));
            assert!((camera.pitch() - STEEPEST).abs() < 1e-9 && roll(&camera) < 1e-9);
        }
    }

    #[test]
    fn w_leads_to_where_the_camera_looks_and_stays_so() {
        // At something in space, seen from some kilometres above the ground.
        for pitch in [0.3, 0.8, 1.4] {
            let mut camera = Camera::new(UP, EARTH_RADIUS + 10_000.0, pitch);
            let start = camera;
            pass(&mut camera, SPRINTING, 30.0, EARTH_RADIUS);
            assert!(length(camera.position) > 1.5 * EARTH_RADIUS);
            let way = sum([(1.0, camera.position), (-1.0, start.position)]);
            assert!(apart(unit(way), start.ahead) < 1e-9);
            assert!(apart(camera.ahead, start.ahead) < 1e-9);
        }
    }

    #[test]
    fn w_leaves_the_ground_for_a_view_up() {
        let mut camera = Camera::new(UP, EARTH_RADIUS + 2.0, 0.6);
        let start = camera;
        pass(&mut camera, SPRINTING, 1.0, EARTH_RADIUS);
        let way = sum([(1.0, camera.position), (-1.0, start.position)]);
        assert!(apart(unit(way), start.ahead) < 1e-6);
        assert!(length(camera.position) > EARTH_RADIUS + 5.0);
    }

    #[test]
    fn from_space_w_leads_where_the_camera_looks_beside_a_planet_too() {
        // At what is just above the horizon, which stands far below what is level.
        let mut camera = Camera::new(UP, 1.3 * EARTH_RADIUS, -0.5);
        let start = camera;
        pass(&mut camera, SPRINTING, 3.0, EARTH_RADIUS);
        let way = sum([(1.0, camera.position), (-1.0, start.position)]);
        assert!(apart(unit(way), start.ahead) < 1e-9);
        assert!(apart(camera.ahead, start.ahead) < 1e-9);
    }

    #[test]
    fn a_view_turns_upright_little_by_little_on_the_way_to_a_body() {
        // Straight at its middle, a little beside that, and further beside.
        for beside in [0.0, 0.02, 0.1, 0.18] {
            for lean in 0..8 {
                let mut camera = Camera::new(UP, 5.0 * EARTH_RADIUS, beside - FRAC_PI_2);
                camera.turn(camera.ahead, f64::from(lean) * PI / 4.0 + 0.01);
                let mut last = [camera.ahead, camera.above];
                while length(camera.position) > 1.2 * EARTH_RADIUS {
                    pass(&mut camera, SPRINTING, ELAPSED, EARTH_RADIUS);
                    let now = [camera.ahead, camera.above];
                    let turned = [0, 1].map(|i| apart(now[i], last[i]));
                    // Never as fast as half a turn in a second, and most of the time far slower.
                    let most = 3.0 * f64::from(ELAPSED);
                    assert!(
                        turned.iter().all(|turned| *turned < most),
                        "{beside} {lean}"
                    );
                    last = now;
                }
                assert!(roll(&camera) < 0.02, "{beside} {lean}: {}", roll(&camera));
                pass(&mut camera, Movement::default(), 0.5, EARTH_RADIUS);
                assert!(roll(&camera) < 1e-8 && dot(camera.above, camera.up()) > 0.0);
            }
        }
    }

    #[test]
    fn a_movement_starts_and_ends_smoothly_and_comes_to_rest() {
        let mut movement = Movement::default();
        let mut last = movement;
        for step in 0..128 {
            let wanted = if step < 64 {
                SPRINTING
            } else {
                Movement::default()
            };
            movement.follow(wanted, ELAPSED);
            let change = (movement.forward - last.forward).abs();
            assert!((0.0..=1.0).contains(&movement.forward) && change < 0.13);
            last = movement;
            if step % 64 == 63 {
                assert_eq!(movement, wanted);
            }
        }
        assert_eq!(movement, Movement::default());
    }

    #[test]
    fn w_leads_around_a_body_for_a_view_to_the_horizon() {
        for height in [100.0, 1e4, 1.5e5] {
            let distance = EARTH_RADIUS + height;
            let horizon = -(EARTH_RADIUS / distance).acos();
            for pitch in [0.05, 0.0, 0.5 * horizon, horizon, horizon - 0.05] {
                let mut camera = Camera::new(UP, distance, pitch);
                let start = camera;
                pass(&mut camera, SPRINTING, 5.0, EARTH_RADIUS);
                assert!((length(camera.position) / distance - 1.0).abs() < 1e-9);
                assert!((camera.pitch() - pitch).abs() < 1e-9);
                let moved = apart(camera.position, start.position);
                assert!(moved > 2.5 * height, "{height} {pitch}: {moved}");
            }
            // To the side as well, wherever the camera looks.
            let mut camera = Camera::new(UP, distance, -1.5);
            let sideways = Movement {
                rightward: 1.0,
                forward: 0.0,
                ..SPRINTING
            };
            pass(&mut camera, sideways, 5.0, EARTH_RADIUS);
            assert!((length(camera.position) / distance - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn opposite_ways_do_not_add_up_to_one_to_the_side() {
        let mut camera = Camera::new(UP, EARTH_RADIUS + 2000.0, STEEPEST);
        let start = camera.position;
        let movement = Movement {
            upward: -1.0,
            ..FORWARD
        };
        pass(&mut camera, movement, 1.0, EARTH_RADIUS);
        assert!(apart(camera.position, start) < 10.0);
    }

    #[test]
    fn haste_doubles_the_speed_but_never_leads_past_a_surface() {
        let moved = |height: f64, upward: f32, haste: f32| {
            let mut camera = Camera::new(UP, EARTH_RADIUS + height, 0.0);
            let movement = Movement {
                upward,
                haste,
                ..Movement::default()
            };
            pass(&mut camera, movement, 1.0, EARTH_RADIUS);
            length(camera.position) - EARTH_RADIUS - height
        };
        for haste in [-1.0, 0.0, 1.0, 2.0] {
            // Down from close to the ground, and up through space.
            let speed = WALK.speed * f64::from(haste).exp2();
            assert!((moved(9.0, -1.0, haste) + speed.min(9.0 + speed)).abs() < 0.2);
            let growth = (f64::from(haste).exp2() / WALK.seconds).exp();
            let left = moved(1e7, -1.0, haste) / 1e7 + 1.0;
            assert!((left * growth - 1.0).abs() < 0.01, "{left} {growth}");
        }
        // Even if there are very few frames.
        let mut camera = Camera::new(UP, EARTH_RADIUS + 1e4, 0.0);
        let sinking = Movement {
            upward: -1.0,
            forward: 0.0,
            haste: 6.0,
            ..SPRINTING
        };
        camera.update(sinking, 1.0, &above_sea(EARTH_RADIUS, &camera));
        assert!((length(camera.position) - EARTH_RADIUS - 5e3).abs() < 1.0);
    }

    #[test]
    fn below_the_ground_the_way_down_is_as_slow_as_the_way_out() {
        let mut camera = Camera::new(UP, EARTH_RADIUS + 1000.0, 0.0);
        let sinking = Movement {
            upward: -1.0,
            forward: 0.0,
            ..SPRINTING
        };
        pass(&mut camera, sinking, 20.0, EARTH_RADIUS);
        let depth = EARTH_RADIUS - length(camera.position);
        assert!((0.0..20.0 * SPRINT.speed).contains(&depth), "{depth}");
    }

    #[test]
    fn any_distance_takes_seconds_and_ends_slowly() {
        // Down from space to the ground.
        let mut camera = Camera::new(UP, 1e11, -FRAC_PI_2);
        let mut seconds = 0.0;
        while length(camera.position) > EARTH_RADIUS + 12.0 {
            pass(&mut camera, SPRINTING, 0.25, EARTH_RADIUS);
            seconds += 0.25;
            assert!(seconds < 60.0, "{:?}", camera.position);
        }
        assert!(length(camera.position) > EARTH_RADIUS);
        assert!(roll(&camera) < 1e-8);
    }
}
