//! How long each frame moves the camera for.

use std::time::Instant;

/// Longest step the camera takes in one frame, in seconds.
const LONGEST_STEP: f64 = 0.1;

/// Turns the uneven moments at which frames start into the even steps at which the
/// display shows them, so that steady movement looks steady.
///
/// It fits a line to those moments: all of them since the pace last changed, and once
/// there are [`FrameClock::MEMORY`] with less weight for older ones.
pub struct FrameClock {
    start: Instant,
    /// When the last frame started, in seconds, and that moment smoothed.
    last: f64,
    time: f64,
    /// Time between the last two frames, and that smoothed.
    interval: f64,
    period: f64,
    /// Moments the line is fitted to.
    count: f64,
    /// The last frame came at quite another moment than expected.
    is_lost: bool,
}
impl FrameClock {
    const MEMORY: f64 = 40.0;

    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            last: 0.0,
            time: 0.0,
            interval: 1.0 / 60.0,
            period: 1.0 / 60.0,
            count: 1.0,
            is_lost: false,
        }
    }

    /// Seconds to advance the camera by in the frame that starts now, never zero.
    pub fn step(&mut self) -> f64 {
        self.step_to(self.start.elapsed().as_secs_f64())
    }
    fn step_to(&mut self, now: f64) -> f64 {
        let before = self.interval;
        self.interval = (now - self.last).max(1e-6);
        self.last = now;
        let error = now - self.time - self.period;
        let tolerance = if self.is_lost { 0.25 } else { 0.75 };
        let step = if error.abs() > tolerance * self.period {
            // One such frame is a hitch, a second one means a different pace.
            if self.is_lost {
                self.period = (before + self.interval) / 2.0;
                self.count = 2.0;
            }
            self.is_lost = !self.is_lost;
            self.time = now;
            self.interval
        } else {
            self.is_lost = false;
            self.count = (self.count + 1.0).min(Self::MEMORY);
            let weight = 1.0 / (self.count * (self.count + 1.0));
            let step = self.period + error * weight * (4.0 * self.count - 2.0);
            self.time += step;
            self.period += error * weight * 6.0;
            step
        };
        step.min(LONGEST_STEP)
    }

    /// Leaves out the time spent waiting without drawing.
    pub fn resume(&mut self) {
        self.last = self.start.elapsed().as_secs_f64() - self.period;
        self.time = self.last;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uneven_frame_starts_become_even_steps() {
        let mut clock = FrameClock::new();
        let period = 1.0 / 300.0;
        let mut previous = 0.0;
        let mut travelled = 0.0;
        for frame in 1..3_000 {
            // Frames start up to a third of a period early or late.
            let jitter = f64::from(frame * 7 % 5 - 2) / 6.0 * period;
            let now = f64::from(frame) * period + jitter;
            let step = clock.step_to(now);
            travelled += step;
            if frame > 200 {
                assert!(
                    (step - previous).abs() < 0.1 * period,
                    "{step} after {previous}"
                );
                assert!((step - period).abs() < 0.1 * period, "{step}");
            }
            previous = step;
        }
        assert!((travelled - 3_000.0 * period).abs() < 0.02);
    }

    #[test]
    fn every_pace_is_picked_up_at_once() {
        let mut clock = FrameClock::new();
        let mut now = 0.0;
        for rate in [300.0, 60.0, 144.0, 240.0, 30.0, 500.0] {
            for frame in 0..100 {
                now += 1.0 / rate;
                let step = clock.step_to(now) * rate;
                assert!(step > 0.0);
                assert!(frame < 4 || (step - 1.0).abs() < 0.1, "{step} at {rate} Hz");
            }
        }
    }

    #[test]
    fn a_long_pause_is_one_bounded_step() {
        let mut clock = FrameClock::new();
        for frame in 1..1_000 {
            clock.step_to(f64::from(frame) / 300.0);
        }
        assert_eq!(clock.step_to(60.0), LONGEST_STEP);
        for frame in 1..10 {
            let step = clock.step_to(60.0 + f64::from(frame) / 300.0);
            assert!((step * 300.0 - 1.0).abs() < 0.1, "{step}");
        }
    }
}
