//! Where the player looks from, and how input moves that.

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
    /// In metres.
    pub position: [f64; 3],
    /// Radians to the right of +z, and above the horizon.
    pub yaw: f32,
    pub pitch: f32,
    /// Vertical, in degrees.
    pub fov: f32,
}
impl Camera {
    pub fn new(height: f64, pitch: f32) -> Self {
        Self {
            position: [96.0, height, -160.0],
            yaw: 0.0,
            pitch,
            fov: FOV,
        }
    }

    /// Moves for `elapsed` seconds.
    pub fn update(&mut self, m: Movement, elapsed: f32) {
        let length =
            (m.rightward * m.rightward + m.upward * m.upward + m.forward * m.forward).sqrt();
        let (speed, fov) = if m.sprinting {
            (SPRINTING_SPEED, SPRINTING_FOV)
        } else {
            (SPEED, FOV)
        };
        if length > 0.0 {
            let way = speed * f64::from(elapsed) / f64::from(length);
            let [rightward, upward, forward] = [m.rightward, m.upward, m.forward].map(f64::from);
            let (sine, cosine) = f64::from(self.yaw).sin_cos();
            self.position[0] += (rightward * cosine + forward * sine) * way;
            self.position[1] += upward * way;
            self.position[2] += (forward * cosine - rightward * sine) * way;
        }
        self.fov += (fov - self.fov) * (1.0 - (-8.0 * elapsed).exp());
        // Come to rest, so that a still image needs no new frame.
        if (fov - self.fov).abs() <= 1e-4 {
            self.fov = fov;
        }
    }

    /// Turns the view by counts of the mouse.
    pub fn look(&mut self, right: f32, up: f32) {
        let yaw = self.yaw + right * SENSITIVITY;
        self.yaw = yaw - (yaw / (2.0 * PI)).round_ties_even() * (2.0 * PI);
        self.pitch = (self.pitch + up * SENSITIVITY).clamp(-STEEPEST, STEEPEST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fov_snaps_cleanly_to_target_without_long_decay_tail() {
        let mut camera = Camera::new(10.0, 0.0);
        camera.fov = 90.0;
        for _ in 0..90 {
            camera.update(Movement::default(), 1.0 / 60.0);
        }
        assert_eq!(camera.fov.to_bits(), 85.0f32.to_bits());
    }

    #[test]
    fn look_wraps_yaw_and_clamps_pitch() {
        let mut camera = Camera::new(10.0, 0.0);
        camera.look(100_000.0, 100_000.0);
        assert!(camera.yaw.abs() <= PI);
        assert!((camera.pitch - 89.0 * PI / 180.0).abs() < 1e-6);
        camera.look(-200_000.0, -200_000.0);
        assert!(camera.yaw.abs() <= PI);
        assert!((camera.pitch + 89.0 * PI / 180.0).abs() < 1e-6);
    }
}
