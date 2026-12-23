//! How fast the player flies: as fast as the wheel says, and the same everywhere.

use crate::population::PARSEC;
use std::time::Instant;

/// Metres per second at the start.
const USUAL: f64 = 10.0;
/// The ends of what the wheel can choose. The fastest flight leads around the universe in some minutes.
const RANGE: [f64; 2] = [0.5, 1e10 * PARSEC];
/// How many times faster one notch of the wheel makes a flight.
const NOTCH: f64 = 1.5;
/// How many times as fast a sprint is.
const SPRINT: f64 = 2.0;

pub struct Pace {
    /// Metres per second without a sprint.
    speed: f64,
    /// By how many notches the wheel has turned one way lately, and when it did last.
    spin: f64,
    turned: Instant,
}
impl Pace {
    pub fn new() -> Self {
        Self {
            speed: USUAL,
            spin: 0.0,
            turned: Instant::now(),
        }
    }
    /// Metres per second.
    pub fn speed(&self, is_sprinting: bool) -> f64 {
        self.speed * if is_sprinting { SPRINT } else { 1.0 }
    }
    /// Takes in how far up the wheel has turned until some moment. The faster it turns, the more
    /// each notch counts, up to three times: there are 19 powers of ten between a walk and a flight
    /// through a galaxy, and 7 more to other ones and around the universe.
    pub fn turn(&mut self, notches: f64, at: Instant) {
        /// Seconds in which most of what the wheel has done is forgotten.
        const MEMORY: f64 = 0.5;
        /// Notches in a row that still count once.
        const FEW: f64 = 2.0;
        if notches == 0.0 {
            return;
        }
        let since = at.saturating_duration_since(self.turned).as_secs_f64();
        self.turned = at;
        self.spin *= (-since / MEMORY).exp();
        if self.spin * notches < 0.0 {
            self.spin = 0.0;
        }
        self.spin += notches;
        let share = (self.spin.abs() / FEW).clamp(1.0, 3.0);
        self.speed = (self.speed * NOTCH.powf(notches * share)).clamp(RANGE[0], RANGE[1]);
    }
}

#[cfg(test)]
impl Pace {
    /// One that the player has chosen, in metres per second.
    pub fn of(speed: f64) -> Self {
        Self {
            speed,
            ..Self::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The speed after some notches with so many seconds between them.
    fn after(notches: i32, pause: f64) -> f64 {
        let mut pace = Pace::new();
        for _ in 0..notches.abs() {
            let at = pace.turned + Duration::from_secs_f64(pause);
            pace.turn(f64::from(notches.signum()), at);
        }
        pace.speed(false)
    }

    #[test]
    fn single_notches_are_even_steps_and_fast_ones_lead_far() {
        for notches in [-3, -1, 0, 1, 2, 7] {
            let expected = USUAL * NOTCH.powi(notches);
            assert!((after(notches, 1.0) / expected - 1.0).abs() < 1e-9);
        }
        assert!(after(8, 0.03) > 15.0 * after(8, 1.0));
        // A few turns of a finger lead from the ground to the stars, and never further than that.
        assert!(after(50, 0.03) > PARSEC);
        assert_eq!(
            [after(1000, 0.03), after(-1000, 0.03)],
            [RANGE[1], RANGE[0]]
        );
    }

    #[test]
    fn the_wheel_turned_back_counts_once_again() {
        let mut pace = Pace::new();
        for _ in 0..20 {
            pace.turn(1.0, pace.turned);
        }
        let fast = pace.speed(false);
        pace.turn(-1.0, pace.turned);
        assert!((pace.speed(false) * NOTCH / fast - 1.0).abs() < 1e-9);
        assert_eq!(pace.speed(true), 2.0 * pace.speed(false));
    }
}
