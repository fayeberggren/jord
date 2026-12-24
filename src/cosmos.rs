//! How light travels through a universe that grows.
//!
//! Places do not move as space grows between them. All distances are those of today, in megaparsecs.
//! Light from far away has been on its way for so long that it shows what was there when the universe
//! was young, and waves of light have grown longer together with space. From beyond the horizon,
//! nothing has had the time to arrive yet.

use std::{array, sync::LazyLock};

/// By how many kilometres per second something gets away from us for each megaparsec that it is away,
/// and the shares of matter and of light in all that there is: "Planck 2018 results. VI. Cosmological
/// parameters", 2020, table 2. The rest is what makes space grow faster and faster.
const GROWTH: f64 = 67.66;
const MATTER: f64 = 0.3111;
const LIGHT: f64 = 9.1e-5;
/// Kilometres that light travels in a second.
const LIGHT_SPEED: f64 = 299_792.458;
/// Years in which light travels a kilometre for each second that something takes a megaparsec for.
const BILLION_YEARS: f64 = 977.79;

/// What light from some distance shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Past {
    /// How many billion years ago it began its way.
    pub ago: f64,
    /// How many times as long as then its waves are.
    pub stretch: f64,
}

/// How far light can have come since the beginning.
pub fn horizon() -> f64 {
    TABLE.0[Table::STEPS - 1][0]
}
/// What can be seen that is some megaparsecs away, unless it is beyond the horizon. O(log steps).
pub fn past(distance: f64) -> Option<Past> {
    let table = &TABLE.0;
    let next = table.partition_point(|entry| entry[0] <= distance);
    let (before, after) = (table.get(next.checked_sub(1)?)?, table.get(next)?);
    let share = (distance - before[0]) / (after[0] - before[0]);
    let [ago, stretch] = [1, 2].map(|part| before[part] + (after[part] - before[part]) * share);
    Some(Past { ago, stretch })
}

/// For light that has been on its way since the universe was smaller and smaller: how far it has come,
/// how many billion years ago that was, and how many times as large as then the universe is.
struct Table(Box<[[f64; 3]; Self::STEPS]>);
static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let (mut distance, mut ago) = (0.0, 0.0);
    // Steps get smaller where the universe was small.
    let size = |step: f64| (1.0 - step / Table::STEPS as f64).powi(3).max(1e-9);
    Table(Box::new(array::from_fn(|step| {
        let entry = [distance, ago, 1.0 / size(step as f64)];
        const PARTS: u32 = 8;
        for part in 0..PARTS {
            let [begin, end] =
                [0, 1].map(|next| size(step as f64 + f64::from(part + next) / f64::from(PARTS)));
            let middle = 0.5 * (begin + end);
            // By which part of itself the universe grew.
            let rate = GROWTH
                * (MATTER / middle.powi(3) + LIGHT / middle.powi(4) + 1.0 - MATTER - LIGHT).sqrt();
            let grown = (begin - end) / middle / rate;
            ago += grown * BILLION_YEARS;
            distance += grown * LIGHT_SPEED / middle;
        }
        entry
    })))
});
impl Table {
    const STEPS: usize = 512;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_universe_is_as_old_and_as_wide_as_measured() {
        let last = TABLE.0[Table::STEPS - 1];
        // Both are from the same table, and from Gott and others, "A Map of the Universe", 2005.
        assert!((13.6..13.9).contains(&last[1]), "{last:?}");
        assert!((13_900.0..14_400.0).contains(&horizon()), "{last:?}");
        assert!(past(horizon()).is_none());
    }

    #[test]
    fn close_by_nothing_is_old() {
        // Light takes 3,26 million years for a megaparsec.
        let near = past(10.0).unwrap();
        assert!((near.ago / 0.0326 - 1.0).abs() < 0.01, "{near:?}");
        assert!((near.stretch - 1.00226).abs() < 1e-4, "{near:?}");
        assert_eq!(
            past(0.0),
            Some(Past {
                ago: 0.0,
                stretch: 1.0
            })
        );
    }
}
