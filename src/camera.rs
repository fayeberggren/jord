use crate::terrain::lerp;
use std::f32::consts::PI;
#[derive(Clone, Copy, Debug, Default)]
pub struct Movement {
    pub rightward: f32,
    pub upward: f32,
    pub forward: f32,
    pub sprinting: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
}
impl Camera {
    pub fn new(height: f64, pitch: f32) -> Self {
        Self {
            position: [96.0, height, -160.0],
            yaw: 0.0,
            pitch,
            fov: 85.0,
        }
    }
    pub fn update(&mut self, m: Movement, elapsed: f32) {
        let length =
            (m.rightward * m.rightward + m.upward * m.upward + m.forward * m.forward).sqrt();
        if length > 0.0 {
            let scale = if m.sprinting { 6.0 } else { 2.5 } * elapsed as f64 / length as f64;
            let (s, c) = (self.yaw.sin() as f64, self.yaw.cos() as f64);
            self.position[0] += (m.rightward as f64 * c + m.forward as f64 * s) * scale;
            self.position[1] += m.upward as f64 * scale;
            self.position[2] += (m.forward as f64 * c - m.rightward as f64 * s) * scale;
        }
        let target_fov = if m.sprinting { 90.0 } else { 85.0 };
        let next_fov = lerp(self.fov, target_fov, 1.0 - (-8.0 * elapsed).exp());
        self.fov = if (target_fov - next_fov).abs() <= 1e-4 {
            target_fov
        } else {
            next_fov
        };
    }
    pub fn look(&mut self, right: f32, up: f32) {
        const BASE: f32 = 57.0 / 200.0 * 0.6 + 0.2;
        const SENSITIVITY: f32 = BASE * BASE * BASE * 8.0 * 0.15 * PI / 180.0;
        let yaw = self.yaw + right * SENSITIVITY;
        self.yaw = yaw - (yaw / (2.0 * PI)).round_ties_even() * (2.0 * PI);
        self.pitch = (self.pitch + up * SENSITIVITY).clamp(-89.0 * PI / 180.0, 89.0 * PI / 180.0);
    }
    pub fn follow_diagnostic_path(&mut self, frame: u64, count: u64, vertical_origin: f64) {
        let motion = 2.max(count / 3);
        let p = frame.min(motion - 1) as f64 / (motion - 1) as f64;
        self.position = [
            -32.0 + p * 32.0,
            vertical_origin + 30.0 + (p * 2.0 * std::f64::consts::PI).sin() * 2.0,
            -16.0 + p * 21.0 + (p * std::f64::consts::PI).sin() * 2.0,
        ];
        let (x, y, z) = (
            -self.position[0],
            vertical_origin + 8.0 - self.position[1],
            5.0 - self.position[2],
        );
        self.yaw = x.atan2(z) as f32;
        self.pitch = y.atan2(x.hypot(z)) as f32;
        self.fov = 85.0;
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
