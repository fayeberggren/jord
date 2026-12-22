//! Where the player looks from, and how input moves that.

use crate::vector::{Vector, cross, dot, length, sum, turned, unit};
use std::f32::consts::PI;

/// In metres per second.
const SPEED: f64 = 2.5;
const SPRINTING_SPEED: f64 = 6.0;
/// Vertical fields of view in degrees.
const FOV: f32 = 85.0;
const SPRINTING_FOV: f32 = 90.0;
/// Radians that the view turns for each count of the mouse: as much as in Minecraft at a
/// sensitivity of 57 %.
const SENSITIVITY: f32 = {
    const BASE: f32 = 0.57 / 2.0 * 0.6 + 0.2;
    (BASE * BASE * BASE * 8.0 * 0.15f32).to_radians()
};
/// The view never turns to where up and down have no direction.
const STEEPEST: f32 = 89.0 * PI / 180.0;

/// Which way the player wants to go, each part from -1 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Movement {
    pub rightward: f32,
    pub upward: f32,
    pub forward: f32,
    pub sprinting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// From the planet's centre, in metres.
    pub position: Vector,
    /// Where the player faces: level, and of length one.
    pub heading: Vector,
    /// How far above that the view leads, in radians.
    pub pitch: f32,
    /// Vertical, in degrees.
    pub fov: f32,
}
impl Camera {
    /// Faces north at a `distance` in metres from the planet's centre in the direction `up`,
    /// which has length one.
    pub fn new(up: Vector, distance: f64, pitch: f32) -> Self {
        // At the poles, any direction is as good as another.
        let north = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
            .map(|north| sum([(1.0, north), (-dot(north, up), up)]))
            .into_iter()
            .find(|north| length(*north) > 1e-6)
            .expect("no direction is parallel to both");
        Self {
            position: up.map(|axis| axis * distance),
            heading: unit(north),
            pitch,
            fov: FOV,
        }
    }
    /// Away from the planet's centre, with length one.
    pub fn up(&self) -> Vector {
        unit(self.position)
    }

    /// Moves for `elapsed` seconds, but no closer to the planet's centre than `core` metres.
    pub fn update(&mut self, m: Movement, elapsed: f32, core: f64) {
        let length =
            (m.rightward * m.rightward + m.upward * m.upward + m.forward * m.forward).sqrt();
        let (speed, fov) = if m.sprinting {
            (SPRINTING_SPEED, SPRINTING_FOV)
        } else {
            (SPEED, FOV)
        };
        if length > 0.0 {
            let way = speed * f64::from(elapsed) / f64::from(length);
            self.go(
                [m.rightward, m.upward, m.forward].map(|part| f64::from(part) * way),
                core,
            );
        }
        self.fov += (fov - self.fov) * (1.0 - (-8.0 * elapsed).exp());
        // Come to rest, so that a still image needs no new frame.
        if (fov - self.fov).abs() <= 1e-4 {
            self.fov = fov;
        }
    }

    /// Goes some metres to the right, up, and ahead: straight on around the planet, so that
    /// the way ends where it began after a whole turn.
    pub fn go(&mut self, [rightward, upward, forward]: [f64; 3], core: f64) {
        let up = self.up();
        let distance = length(self.position);
        let way = rightward.hypot(forward);
        let mut next = up;
        if way > 0.0 {
            let ahead = sum([
                (rightward / way, cross(up, self.heading)),
                (forward / way, self.heading),
            ]);
            let (sine, cosine) = (way / distance).sin_cos();
            next = unit(sum([(cosine, up), (sine, ahead)]));
            let heading = turned(self.heading, up, next);
            self.heading = unit(sum([(1.0, heading), (-dot(heading, next), next)]));
        }
        let distance = (distance + upward).max(core);
        self.position = next.map(|axis| axis * distance);
    }

    /// Turns the view by counts of the mouse.
    pub fn look(&mut self, right: f32, up: f32) {
        self.turn(f64::from(right * SENSITIVITY));
        self.pitch = (self.pitch + up * SENSITIVITY).clamp(-STEEPEST, STEEPEST);
    }
    /// Turns to the right by an angle in radians.
    pub fn turn(&mut self, angle: f64) {
        // Turning by nothing must not change the last digits either.
        if angle != 0.0 {
            let (sine, cosine) = angle.sin_cos();
            let right = cross(self.up(), self.heading);
            self.heading = unit(sum([(cosine, self.heading), (sine, right)]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::EARTH_RADIUS;

    fn somewhere() -> Camera {
        Camera::new(unit([0.3, 0.8, -0.4]), EARTH_RADIUS + 10.0, -0.5)
    }
    fn apart(a: Vector, b: Vector) -> f64 {
        length(sum([(1.0, a), (-1.0, b)]))
    }

    #[test]
    fn fov_snaps_cleanly_to_target_without_long_decay_tail() {
        let mut camera = somewhere();
        camera.fov = 90.0;
        for _ in 0..90 {
            camera.update(Movement::default(), 1.0 / 60.0, 0.0);
        }
        assert_eq!(camera.fov.to_bits(), 85.0f32.to_bits());
    }

    #[test]
    fn movement_follows_the_view_and_is_as_fast_in_every_direction() {
        let forward = Movement {
            forward: 1.0,
            ..Default::default()
        };
        let diagonal = Movement {
            rightward: -1.0,
            upward: 1.0,
            forward: 1.0,
            sprinting: true,
        };
        let part = SPRINTING_SPEED / f64::sqrt(3.0);
        // To the east, up, and to the north. Looking down does not lead down.
        for (turn, movement, expected) in [
            (0.0, Movement::default(), [0.0; 3]),
            (0.0, forward, [0.0, 0.0, SPEED]),
            (90.0, forward, [SPEED, 0.0, 0.0]),
            (0.0, diagonal, [-part, part, part]),
            (90.0, diagonal, [part; 3]),
            (180.0, diagonal, [part, part, -part]),
        ] {
            let mut camera = somewhere();
            let north = camera.heading;
            let up = camera.up();
            let start = camera.position;
            camera.turn(f64::to_radians(turn));
            for _ in 0..50 {
                camera.update(movement, 0.02, 0.0);
            }
            let moved = sum([(1.0, camera.position), (-1.0, start)]);
            let moved = [cross(up, north), up, north].map(|axis| dot(moved, axis));
            let error = apart(moved, expected);
            assert!(error < 1e-5, "{turn} {movement:?}: {moved:?}");
        }
    }

    #[test]
    fn walking_straight_on_leads_around_the_planet() {
        let mut camera = Camera::new(unit([0.3, 0.8, -0.4]), 500.0, 0.0);
        camera.turn(1.0);
        let start = camera;
        let steps = 10_000;
        let around = 2.0 * std::f64::consts::PI * 500.0;
        for step in 1..=steps {
            camera.go([0.0, 0.0, around / f64::from(steps)], 0.0);
            if step == steps / 2 {
                assert!(apart(camera.position, start.position.map(|axis| -axis)) < 1e-6);
            }
        }
        assert!(apart(camera.position, start.position) < 1e-6);
        assert!(apart(camera.heading, start.heading) < 1e-9);
    }

    #[test]
    fn nothing_leads_into_the_core() {
        let mut camera = Camera::new([0.0, 1.0, 0.0], 100.0, 0.0);
        camera.go([3.0, -99.0, 4.0], 25.0);
        assert!((length(camera.position) - 25.0).abs() < 1e-9);
        assert!(dot(camera.heading, camera.position).abs() < 1e-9);
    }

    #[test]
    fn look_turns_the_heading_and_clamps_pitch() {
        let mut camera = somewhere();
        camera.look(0.0, 0.0);
        assert_eq!(camera, somewhere());
        for (counts, pitch) in [(100_000.0, STEEPEST), (-200_000.0, -STEEPEST)] {
            camera.look(counts, counts);
            assert_eq!(camera.pitch, pitch);
            assert!((length(camera.heading) - 1.0).abs() < 1e-12);
            assert!(dot(camera.heading, camera.up()).abs() < 1e-9);
        }
    }
}
