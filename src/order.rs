//! Sorting. The compiler makes the sort of the standard library anew for each type and order, at 5
//! to 9 kB each, so all lists that are sorted while the game runs share one here.

/// Where a number comes among all others, in the order of [`f64::total_cmp`]. That of the negative
/// number is the reverse of it.
pub fn rank(value: f64) -> i64 {
    let bits = value.to_bits() as i64;
    bits ^ ((bits >> 63) as u64 >> 1) as i64
}

/// Sorts by a key that is found once for each item. Items with the same one stay in the order they
/// were in. O(items * log items).
pub fn sort_by_key<T>(items: &mut [T], key: impl Fn(&T) -> i64) {
    let keys = items.iter().zip(0..);
    let mut order: Vec<(i64, u32)> = keys.map(|(item, place)| (key(item), place)).collect();
    sort(&mut order);
    // Each place now names the one that its item comes from. Items that wait for each other's
    // places form rings.
    for start in 0..order.len() {
        let mut place = start;
        loop {
            let from = std::mem::replace(&mut order[place].1, place as u32) as usize;
            if from == start {
                break;
            }
            items.swap(place, from);
            place = from;
        }
    }
}
/// O(items * log items).
#[inline(never)]
fn sort(order: &mut [(i64, u32)]) {
    order.sort_unstable();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_like_the_standard_library() {
        let mut random = 1_u64;
        for count in [0, 1, 2, 3, 20, 21, 300, 5000] {
            let items: Vec<(f64, usize)> = (0..count)
                .map(|index| {
                    random = random
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(99);
                    // Few enough values that many are the same, and both kinds of zero.
                    let value = (random >> 40) as i32 % 100;
                    (
                        f64::from(value) * if index % 2 == 0 { 0.5 } else { -0.5 },
                        index,
                    )
                })
                .collect();
            let (mut up, mut down) = (items.clone(), items.clone());
            sort_by_key(&mut up, |item| rank(item.0));
            sort_by_key(&mut down, |item| rank(-item.0));
            let mut expected = items;
            expected.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Compared as text, because the two zeros are equal.
            assert_eq!(format!("{up:?}"), format!("{expected:?}"));
            expected.sort_by_key(|item| item.1);
            expected.sort_by(|a, b| b.0.total_cmp(&a.0));
            assert_eq!(format!("{down:?}"), format!("{expected:?}"));
        }
    }
}
