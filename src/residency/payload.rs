use crate::gpu_data::layout::{PACKED_PAGE_WORD_COUNT, PACKED_PAGES_PER_SLAB, PAGE_WORD_COUNT};
use std::collections::BTreeSet;

const _: () = assert!(PACKED_PAGE_WORD_COUNT * PACKED_PAGES_PER_SLAB <= PAGE_WORD_COUNT);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageStorage {
    Full,
    Packed,
}

impl PageStorage {
    pub fn units(self) -> usize {
        match self {
            Self::Full => PACKED_PAGES_PER_SLAB,
            Self::Packed => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadMove {
    pub source_word: u32,
    pub destination_word: u32,
    pub word_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadWordOffset(u32);

impl PayloadWordOffset {
    pub fn word(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Location {
    Full(usize),
    Packed { slab: usize, position: usize },
}

impl Location {
    fn offset(self) -> PayloadWordOffset {
        let word = match self {
            Self::Full(slab) => slab * PAGE_WORD_COUNT,
            Self::Packed { slab, position } => {
                slab * PAGE_WORD_COUNT + position * PACKED_PAGE_WORD_COUNT
            }
        };
        PayloadWordOffset(
            u32::try_from(word).expect("Payload slab addresses were checked at creation"),
        )
    }

    fn storage(self) -> PageStorage {
        match self {
            Self::Full(_) => PageStorage::Full,
            Self::Packed { .. } => PageStorage::Packed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Slab {
    Empty,
    Full(usize),
    Packed([Option<usize>; PACKED_PAGES_PER_SLAB]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadAllocator {
    slabs: Vec<Slab>,
    owners: Vec<Option<Location>>,
    /// Recycled empty slabs below `fresh_slab`; slabs `fresh_slab..slabs.len()` are untouched.
    empty: BTreeSet<usize>,
    fresh_slab: usize,
    partial: [BTreeSet<usize>; PACKED_PAGES_PER_SLAB],
    used_units: usize,
}

impl PayloadAllocator {
    /// Time complexity: O(S) for zero-initializing the slab vector of `S = slab_count` slabs.
    pub fn new(slab_count: usize) -> Self {
        assert!(
            slab_count
                .checked_mul(PAGE_WORD_COUNT)
                .is_some_and(|words| u32::try_from(words).is_ok()),
            "Payload pool exceeds its 32-bit word address space"
        );
        Self {
            slabs: vec![Slab::Empty; slab_count],
            owners: Vec::new(),
            empty: BTreeSet::new(),
            fresh_slab: 0,
            partial: std::array::from_fn(|_| BTreeSet::new()),
            used_units: 0,
        }
    }

    pub fn free_units(&self) -> usize {
        self.slabs.len() * PACKED_PAGES_PER_SLAB - self.used_units
    }

    pub fn grow(&mut self, new_slab_count: usize) -> bool {
        if new_slab_count < self.slabs.len()
            || new_slab_count
                .checked_mul(PAGE_WORD_COUNT)
                .is_none_or(|words| u32::try_from(words).is_err())
            || new_slab_count.checked_mul(PACKED_PAGES_PER_SLAB).is_none()
        {
            return false;
        }
        let previous_count = self.slabs.len();
        if new_slab_count == previous_count {
            return true;
        }
        if self
            .slabs
            .try_reserve_exact(new_slab_count - previous_count)
            .is_err()
        {
            return false;
        }
        self.slabs.resize(new_slab_count, Slab::Empty);
        true
    }

    pub fn used_units(&self) -> usize {
        self.used_units
    }

    pub fn offset(&self, owner: usize) -> Option<PayloadWordOffset> {
        self.owners
            .get(owner)
            .and_then(|location| location.map(Location::offset))
    }

    /// Reserve new resident-slot owners below `slab_count * 5` atomically. Apply
    /// returned copies before overwriting source slabs or publishing new offsets.
    pub fn allocate(&mut self, pages: &[(usize, PageStorage)]) -> Option<Vec<PayloadMove>> {
        let mut pages = pages.to_vec();
        pages.sort_unstable_by_key(|(owner, _)| *owner);
        if pages.windows(2).any(|pair| pair[0].0 == pair[1].0)
            || pages.iter().any(|(owner, _)| {
                *owner >= self.slabs.len() * PACKED_PAGES_PER_SLAB
                    || self.owners.get(*owner).is_some_and(Option::is_some)
            })
        {
            return None;
        }
        let units = pages
            .iter()
            .try_fold(0usize, |sum, (_, storage)| sum.checked_add(storage.units()))?;
        if units > self.free_units() {
            return None;
        }
        let full_count = pages
            .iter()
            .filter(|(_, storage)| *storage == PageStorage::Full)
            .count();
        let mut full_slabs: Vec<_> = self
            .empty
            .iter()
            .copied()
            .chain(self.fresh_slab..self.slabs.len())
            .take(full_count)
            .collect();
        let mut reclaimed = Vec::new();
        for (count, partial) in self
            .partial
            .iter()
            .enumerate()
            .take(PACKED_PAGES_PER_SLAB)
            .skip(1)
        {
            let needed = full_count - full_slabs.len();
            for slab in partial.iter().copied().take(needed) {
                full_slabs.push(slab);
                reclaimed.push((slab, count));
            }
        }
        assert_eq!(
            full_slabs.len(),
            full_count,
            "The free unit budget supplies enough reclaimable slabs"
        );
        if let Some((last_owner, _)) = pages.last() {
            self.owners
                .resize(self.owners.len().max(last_owner + 1), None);
        }
        for &slab in &full_slabs {
            if slab < self.fresh_slab {
                self.empty.remove(&slab);
            } else {
                debug_assert_eq!(slab, self.fresh_slab);
                self.fresh_slab += 1;
            }
        }
        for (slab, count) in &reclaimed {
            self.partial[*count].remove(slab);
        }
        // Reserve every source slab before selecting destinations. A move can
        // only target a surviving slab, so one copy batch has no copy chains.
        let mut moves = Vec::new();
        for (slab, _) in reclaimed {
            let Slab::Packed(owners) = self.slabs[slab] else {
                unreachable!("Only partial packed slabs are reclaimed");
            };
            for owner in owners.into_iter().flatten() {
                let source_word = self.owners[owner].unwrap().offset().word();
                let destination_word = self.place_packed(owner).word();
                moves.push(PayloadMove {
                    source_word,
                    destination_word,
                    word_count: PACKED_PAGE_WORD_COUNT as u32,
                });
            }
            self.slabs[slab] = Slab::Empty;
        }
        let full_owners = pages
            .iter()
            .filter_map(|(owner, storage)| (*storage == PageStorage::Full).then_some(*owner));
        for (owner, slab) in full_owners.zip(full_slabs) {
            self.slabs[slab] = Slab::Full(owner);
            self.owners[owner] = Some(Location::Full(slab));
        }
        for (owner, storage) in pages {
            if storage == PageStorage::Packed {
                self.place_packed(owner);
            }
        }
        self.used_units += units;
        Some(moves)
    }

    fn place_packed(&mut self, owner: usize) -> PayloadWordOffset {
        let available = (1..PACKED_PAGES_PER_SLAB).rev().find_map(|count| {
            self.partial[count]
                .first()
                .copied()
                .map(|slab| (slab, count))
        });
        let (slab, count) = match available {
            Some((slab, count)) => {
                self.partial[count].remove(&slab);
                (slab, count)
            }
            None => {
                let slab = self
                    .empty
                    .pop_first()
                    .or_else(|| {
                        (self.fresh_slab < self.slabs.len()).then(|| {
                            let slab = self.fresh_slab;
                            self.fresh_slab += 1;
                            slab
                        })
                    })
                    .expect("Packed allocations fit the unit budget");
                self.slabs[slab] = Slab::Packed([None; PACKED_PAGES_PER_SLAB]);
                (slab, 0)
            }
        };
        let Slab::Packed(owners) = &mut self.slabs[slab] else {
            unreachable!("Only packed slabs are indexed as partial");
        };
        let position = owners
            .iter()
            .position(Option::is_none)
            .expect("Partial slabs have a hole");
        owners[position] = Some(owner);
        if count + 1 < PACKED_PAGES_PER_SLAB {
            self.partial[count + 1].insert(slab);
        }
        let location = Location::Packed { slab, position };
        self.owners[owner] = Some(location);
        location.offset()
    }

    pub fn release(&mut self, owner: usize) -> bool {
        let Some(location) = self.owners.get_mut(owner).and_then(Option::take) else {
            return false;
        };
        match location {
            Location::Full(slab) => {
                self.slabs[slab] = Slab::Empty;
                self.empty.insert(slab);
            }
            Location::Packed { slab, position } => {
                let Slab::Packed(owners) = &mut self.slabs[slab] else {
                    unreachable!("Packed owners belong to packed slabs");
                };
                let count = owners.iter().flatten().count();
                if count < PACKED_PAGES_PER_SLAB {
                    self.partial[count].remove(&slab);
                }
                owners[position] = None;
                if count == 1 {
                    self.slabs[slab] = Slab::Empty;
                    self.empty.insert(slab);
                } else {
                    self.partial[count - 1].insert(slab);
                }
            }
        }
        self.used_units -= location.storage().units();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_count(storage: PageStorage) -> usize {
        match storage {
            PageStorage::Full => PAGE_WORD_COUNT,
            PageStorage::Packed => PACKED_PAGE_WORD_COUNT,
        }
    }

    fn assert_consistent(allocator: &PayloadAllocator) {
        let mut expected_owners = vec![None; allocator.owners.len()];
        let mut expected_empty = BTreeSet::new();
        let mut expected_partial: [BTreeSet<usize>; PACKED_PAGES_PER_SLAB] =
            std::array::from_fn(|_| BTreeSet::new());
        let mut used_units = 0;
        for (slab, state) in allocator.slabs.iter().enumerate() {
            match state {
                Slab::Empty => {
                    expected_empty.insert(slab);
                }
                Slab::Full(owner) => {
                    assert!(
                        expected_owners[*owner]
                            .replace(Location::Full(slab))
                            .is_none()
                    );
                    used_units += PageStorage::Full.units();
                }
                Slab::Packed(owners) => {
                    let count = owners.iter().flatten().count();
                    assert!(count > 0);
                    if count < PACKED_PAGES_PER_SLAB {
                        expected_partial[count].insert(slab);
                    }
                    used_units += count;
                    for (position, owner) in owners.iter().enumerate() {
                        if let Some(owner) = owner {
                            assert!(
                                expected_owners[*owner]
                                    .replace(Location::Packed { slab, position })
                                    .is_none()
                            );
                        }
                    }
                }
            }
        }
        assert_eq!(allocator.owners, expected_owners);
        let actual_empty: BTreeSet<usize> = allocator
            .empty
            .iter()
            .copied()
            .chain(allocator.fresh_slab..allocator.slabs.len())
            .collect();
        assert_eq!(actual_empty, expected_empty);
        assert!(allocator.empty.iter().all(|&s| s < allocator.fresh_slab));
        assert_eq!(allocator.partial, expected_partial);
        assert_eq!(allocator.used_units(), used_units);
        assert_eq!(
            allocator.free_units() + used_units,
            allocator.slabs.len() * PACKED_PAGES_PER_SLAB
        );
        let mut ranges: Vec<_> = allocator
            .owners
            .iter()
            .enumerate()
            .filter_map(|(owner, location)| {
                location.map(|location| {
                    let start = allocator.offset(owner).unwrap().word() as usize;
                    (start, start + word_count(location.storage()))
                })
            })
            .collect();
        ranges.sort_unstable();
        for range in &ranges {
            assert!(range.1 <= allocator.slabs.len() * PAGE_WORD_COUNT);
        }
        for pair in ranges.windows(2) {
            assert!(pair[0].1 <= pair[1].0, "Resident payloads overlap");
        }
    }

    fn allocate_and_copy(
        allocator: &mut PayloadAllocator,
        memory: &mut [u32],
        pages: &[(usize, PageStorage)],
    ) -> Option<Vec<PayloadMove>> {
        let previous_allocator = allocator.clone();
        let previous_memory = memory.to_vec();
        let result = allocator.allocate(pages);
        let Some(moves) = &result else {
            assert_eq!(*allocator, previous_allocator);
            return result;
        };
        let intersects = |a: u32, b: u32, count: u32| a < b + count && b < a + count;
        for (index, movement) in moves.iter().enumerate() {
            assert_eq!(movement.word_count, PACKED_PAGE_WORD_COUNT as u32);
            assert!(previous_allocator.owners.iter().flatten().any(|location| {
                location.storage() == PageStorage::Packed
                    && location.offset().word() == movement.source_word
            }));
            for other in moves {
                assert!(
                    !intersects(
                        movement.source_word,
                        other.destination_word,
                        movement.word_count
                    ),
                    "A copy destination overlaps a copy source"
                );
            }
            for other in &moves[..index] {
                assert!(!intersects(
                    movement.source_word,
                    other.source_word,
                    movement.word_count
                ));
                assert!(!intersects(
                    movement.destination_word,
                    other.destination_word,
                    movement.word_count
                ));
            }
            let source = movement.source_word as usize;
            let destination = movement.destination_word as usize;
            let count = movement.word_count as usize;
            memory[destination..destination + count]
                .copy_from_slice(&previous_memory[source..source + count]);
        }
        for (owner, storage) in pages {
            let destination = allocator.offset(*owner).unwrap().word() as usize;
            memory[destination..destination + word_count(*storage)].fill(*owner as u32 + 1);
        }
        for (owner, location) in allocator.owners.iter().enumerate() {
            let Some(location) = location else {
                continue;
            };
            let start = location.offset().word() as usize;
            assert!(
                memory[start..start + word_count(location.storage())]
                    .iter()
                    .all(|word| *word == owner as u32 + 1),
                "Copies and new writes must preserve every resident payload"
            );
        }
        assert_consistent(allocator);
        result
    }

    #[test]
    fn growth_preserves_compacted_payloads_and_admits_new_full_and_packed_pages() {
        let mut allocator = PayloadAllocator::new(3);
        let mut memory = vec![0; 3 * PAGE_WORD_COUNT];
        let pages: Vec<_> = (0..15).map(|owner| (owner, PageStorage::Packed)).collect();
        allocate_and_copy(&mut allocator, &mut memory, &pages).unwrap();
        for owner in [0, 1, 5, 6, 10] {
            assert!(allocator.release(owner));
        }
        let moves =
            allocate_and_copy(&mut allocator, &mut memory, &[(0, PageStorage::Full)]).unwrap();
        assert_eq!(moves.len(), 3);
        let previous = allocator.clone();
        let previous_memory = memory.clone();
        assert!(allocator.grow(5));
        assert_eq!(&allocator.slabs[..3], &previous.slabs);
        assert_eq!(allocator.owners, previous.owners);
        assert_eq!(allocator.partial, previous.partial);
        assert_eq!(allocator.used_units(), previous.used_units());
        assert_eq!(allocator.free_units(), 10);
        let empty_slabs: BTreeSet<usize> = allocator
            .empty
            .iter()
            .copied()
            .chain(allocator.fresh_slab..allocator.slabs.len())
            .collect();
        assert_eq!(empty_slabs, BTreeSet::from([3, 4]));
        memory.resize(5 * PAGE_WORD_COUNT, 0);
        assert_eq!(&memory[..previous_memory.len()], &previous_memory);
        allocate_and_copy(
            &mut allocator,
            &mut memory,
            &[(15, PageStorage::Full), (16, PageStorage::Packed)],
        )
        .unwrap();
        for owner in 0..previous.owners.len() {
            assert_eq!(allocator.offset(owner), previous.offset(owner));
        }
        assert_consistent(&allocator);
        let grown = allocator.clone();
        assert!(allocator.grow(5));
        assert_eq!(allocator, grown);
    }

    #[test]
    fn growth_rejects_shrink_and_address_overflow_without_mutation() {
        let mut allocator = PayloadAllocator::new(2);
        allocator.allocate(&[(7, PageStorage::Packed)]).unwrap();
        let previous = allocator.clone();
        for count in [0, 1, usize::MAX, u32::MAX as usize / PAGE_WORD_COUNT + 1] {
            assert!(!allocator.grow(count));
            assert_eq!(allocator, previous);
        }
    }

    #[test]
    fn full_page_reclaims_fragmented_packed_space() {
        let mut allocator = PayloadAllocator::new(3);
        let pages: Vec<_> = (0..15).map(|owner| (owner, PageStorage::Packed)).collect();
        assert_eq!(allocator.allocate(&pages), Some(Vec::new()));
        for owner in [0, 1, 5, 6, 10] {
            assert!(allocator.release(owner));
        }
        assert_eq!(allocator.free_units(), 5);
        let moves = allocator
            .allocate(&[(0, PageStorage::Full)])
            .expect("Five scattered free units must admit a full payload");
        assert_eq!(moves.len(), 3);
        assert_eq!(allocator.used_units(), 15);
        assert_eq!(allocator.offset(0).unwrap().word(), 0);
        for movement in &moves {
            assert_eq!(movement.word_count, PACKED_PAGE_WORD_COUNT as u32);
            assert!(movement.source_word < PAGE_WORD_COUNT as u32);
            assert!(movement.destination_word >= PAGE_WORD_COUNT as u32);
        }
        assert_consistent(&allocator);
    }

    #[test]
    fn multiple_reclaimed_slabs_have_disjoint_copy_sources_and_destinations() {
        let mut allocator = PayloadAllocator::new(5);
        let mut memory = vec![0; 5 * PAGE_WORD_COUNT];
        let pages: Vec<_> = (0..25).map(|owner| (owner, PageStorage::Packed)).collect();
        allocate_and_copy(&mut allocator, &mut memory, &pages).unwrap();
        for slab in 0..5 {
            for position in 0..3 {
                assert!(allocator.release(slab * 5 + position));
            }
        }
        let moves = allocate_and_copy(
            &mut allocator,
            &mut memory,
            &[
                (0, PageStorage::Full),
                (1, PageStorage::Full),
                (2, PageStorage::Full),
            ],
        )
        .unwrap();
        assert_eq!(moves.len(), 6);
        assert_eq!(allocator.free_units(), 0);
        for owner in 0..3 {
            assert_eq!(
                allocator.offset(owner).unwrap().word() as usize,
                owner * PAGE_WORD_COUNT
            );
        }
    }

    #[test]
    fn mixed_batch_reserves_full_slabs_before_new_packed_payloads() {
        let mut allocator = PayloadAllocator::new(4);
        let mut memory = vec![0; 4 * PAGE_WORD_COUNT];
        let pages: Vec<_> = (0..20).map(|owner| (owner, PageStorage::Packed)).collect();
        allocate_and_copy(&mut allocator, &mut memory, &pages).unwrap();
        for owner in [0, 1, 2, 5, 6, 7, 10, 11] {
            assert!(allocator.release(owner));
        }
        let moves = allocate_and_copy(
            &mut allocator,
            &mut memory,
            &[
                (0, PageStorage::Packed),
                (1, PageStorage::Full),
                (2, PageStorage::Packed),
                (5, PageStorage::Packed),
            ],
        )
        .unwrap();
        assert_eq!(moves.len(), 2);
        assert_eq!(allocator.free_units(), 0);
    }

    #[test]
    fn empty_slabs_are_used_before_moving_packed_owners() {
        let mut allocator = PayloadAllocator::new(2);
        assert!(
            allocator
                .allocate(&[(1, PageStorage::Packed)])
                .unwrap()
                .is_empty()
        );
        let packed = allocator.offset(1);
        assert!(
            allocator
                .allocate(&[(2, PageStorage::Full)])
                .unwrap()
                .is_empty()
        );
        assert_eq!(allocator.offset(1), packed);
        assert_eq!(
            allocator.offset(2).unwrap().word() as usize,
            PAGE_WORD_COUNT
        );
        assert_consistent(&allocator);
    }

    #[test]
    fn rejected_batches_and_unknown_releases_do_not_mutate_state() {
        let mut allocator = PayloadAllocator::new(2);
        allocator.allocate(&[(7, PageStorage::Packed)]).unwrap();
        for pages in [
            vec![(7, PageStorage::Full)],
            vec![(8, PageStorage::Full), (8, PageStorage::Packed)],
            vec![(8, PageStorage::Full), (9, PageStorage::Full)],
            vec![(usize::MAX, PageStorage::Packed)],
            vec![(10, PageStorage::Packed)],
        ] {
            let previous = allocator.clone();
            assert!(allocator.allocate(&pages).is_none());
            assert_eq!(allocator, previous);
        }
        let previous = allocator.clone();
        assert!(!allocator.release(99));
        assert_eq!(allocator, previous);
        assert!(allocator.release(7));
        assert_eq!(allocator.offset(7), None);
        let previous = allocator.clone();
        assert!(!allocator.release(7));
        assert_eq!(allocator, previous);
        allocator.allocate(&[(7, PageStorage::Full)]).unwrap();
        assert_eq!(allocator.used_units(), 5);
        assert_consistent(&allocator);
    }

    #[test]
    fn input_order_does_not_change_allocations_and_clones_are_independent() {
        let mut initial = PayloadAllocator::new(2);
        let pages: Vec<_> = (0..10).map(|owner| (owner, PageStorage::Packed)).collect();
        initial.allocate(&pages).unwrap();
        for owner in [0, 1, 2, 5, 6, 7] {
            initial.release(owner);
        }
        let mut forward = initial.clone();
        let mut reverse = initial.clone();
        let pages = [(0, PageStorage::Packed), (1, PageStorage::Full)];
        assert_eq!(
            forward.allocate(&pages),
            reverse.allocate(&[pages[1], pages[0]])
        );
        assert_eq!(forward, reverse);
        assert!(forward.release(0));
        assert!(reverse.offset(0).is_some());
        assert!(initial.offset(0).is_none());
        assert_consistent(&forward);
        assert_consistent(&reverse);
    }

    #[test]
    fn zero_capacity_and_empty_batches_are_valid() {
        let mut allocator = PayloadAllocator::new(0);
        assert_eq!(allocator.allocate(&[]), Some(Vec::new()));
        assert_eq!(allocator.allocate(&[(1, PageStorage::Packed)]), None);
        assert!(!allocator.release(1));
        assert_consistent(&allocator);
    }

    #[test]
    fn oversized_pools_fail_before_allocating_metadata() {
        for slab_count in [usize::MAX, u32::MAX as usize / PAGE_WORD_COUNT + 1] {
            assert!(std::panic::catch_unwind(|| PayloadAllocator::new(slab_count)).is_err());
        }
    }

    #[test]
    fn randomized_transactions_match_unit_budget_and_preserve_payloads() {
        for slab_count in 1..=8 {
            for seed in 1..=16u64 {
                let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                let mut next = || {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    random
                };
                let mut allocator = PayloadAllocator::new(slab_count);
                let mut memory = vec![0; slab_count * PAGE_WORD_COUNT];
                for _ in 0..500 {
                    if next().is_multiple_of(3) {
                        let owner =
                            (next() % (slab_count * PACKED_PAGES_PER_SLAB + 8) as u64) as usize;
                        let present = allocator.offset(owner).is_some();
                        assert_eq!(allocator.release(owner), present);
                        assert_consistent(&allocator);
                    } else {
                        let pages: Vec<_> = (0..next() % 4 + 1)
                            .map(|_| {
                                let owner = (next()
                                    % (slab_count * PACKED_PAGES_PER_SLAB + 8) as u64)
                                    as usize;
                                let storage = if next().is_multiple_of(3) {
                                    PageStorage::Full
                                } else {
                                    PageStorage::Packed
                                };
                                (owner, storage)
                            })
                            .collect();
                        let unique: BTreeSet<_> = pages.iter().map(|(owner, _)| *owner).collect();
                        let units: usize = pages.iter().map(|(_, storage)| storage.units()).sum();
                        let fits = unique.len() == pages.len()
                            && pages.iter().all(|(owner, _)| {
                                *owner < slab_count * PACKED_PAGES_PER_SLAB
                                    && allocator.offset(*owner).is_none()
                            })
                            && units <= allocator.free_units();
                        assert_eq!(
                            allocate_and_copy(&mut allocator, &mut memory, &pages).is_some(),
                            fits,
                            "Allocation feasibility must depend on units, not fragmentation"
                        );
                    }
                }
            }
        }
    }
}
