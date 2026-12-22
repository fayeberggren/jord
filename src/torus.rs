//! Where a sector's data lies in its level's tables. Positions repeat after [`SLOTS`]
//! sectors along each axis, so data stays in place while a level's box moves.

/// Slots along each edge of a level: one bit each in a `u64`.
pub const SLOTS: i64 = 64;

/// The slot of a sector coordinate.
pub fn slot(axis: i64) -> usize {
    axis.rem_euclid(SLOTS) as usize
}

/// The sector that `slot` stands for among the [`SLOTS`] from `bottom` upwards.
pub fn sector(bottom: i64, slot: u32) -> i64 {
    bottom + (i64::from(slot) - bottom).rem_euclid(SLOTS)
}
