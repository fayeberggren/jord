//! Chance that is always the same.

use crate::vector::Vector;
use std::f64::consts::PI;

/// Numbers that look random, all of which follow from the first ones.
pub struct Random(u64);
impl Random {
    /// O(sources).
    pub fn new(sources: &[u64]) -> Self {
        let mut random = Self(0);
        for source in sources {
            random.0 = random.next() ^ source;
        }
        random
    }
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ mixed >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ mixed >> 31
    }
    /// A whole number of that many bits.
    pub fn bits(&mut self, count: u32) -> u64 {
        self.next() >> (64 - count)
    }
    /// From 0 up to but without 1.
    pub fn share(&mut self) -> f64 {
        self.bits(53) as f64 / (1u64 << 53) as f64
    }
    /// From a normal distribution around 0 with a deviation of 1, nearly: how many of 64 bits are
    /// set, and a share of one more.
    // Its bits are counted without an instruction for that, which is long.
    #[inline(never)]
    pub fn normal(&mut self) -> f64 {
        let set = self.next().count_ones();
        0.25 * (f64::from(set) - 32.5 + self.share())
    }
    /// Any direction, with a length of one.
    pub fn direction(&mut self) -> Vector {
        let height = 2.0 * self.share() - 1.0;
        let (sine, cosine) = (2.0 * PI * self.share()).sin_cos();
        let side = (1.0 - height * height).sqrt();
        [side * cosine, height, side * sine]
    }
    /// How often something happens that happens `mean` times on average. O(mean).
    pub fn count(&mut self, mean: f64) -> u32 {
        let (least, mut product, mut count) = ((-mean).exp(), self.share(), 0);
        while product > least {
            product *= self.share();
            count += 1;
        }
        count
    }
}
