//! Masks of 64 bits.

/// A mask with the lowest `count` bits set, for any `count`.
#[inline(always)]
pub fn low_bits(count: u32) -> u64 {
    if count >= 64 { !0 } else { (1 << count) - 1 }
}

/// The set bits of a mask, lowest first.
#[inline(always)]
pub fn set_bits(mut mask: u64) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        (mask != 0).then(|| {
            let bit = mask.trailing_zeros();
            mask &= mask - 1;
            bit
        })
    })
}
