use super::{
    ResidentPageDescription,
    payload::{PageStorage, PayloadAllocator, PayloadMove, PayloadWordOffset},
};
use crate::{
    fast_hash::{FastBuildHasher, FastHashMap, FastHashSet},
    voxel_hierarchy::PageKey,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagePayload {
    PackedColumns,
    ColumnMasks,
    ProceduralHeights { seed: u32 },
}

impl PagePayload {
    pub fn storage(self) -> PageStorage {
        match self {
            Self::PackedColumns => PageStorage::Packed,
            Self::ColumnMasks | Self::ProceduralHeights { .. } => PageStorage::Full,
        }
    }

    pub(super) fn key(self, page: PageKey) -> PayloadKey {
        match self {
            Self::PackedColumns => PayloadKey::Packed(page),
            Self::ColumnMasks => PayloadKey::Columns(page),
            Self::ProceduralHeights { seed } => PayloadKey::Heights {
                seed,
                lod: page.lod,
                x: page.x,
                z: page.z,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum PayloadKey {
    Packed(PageKey),
    Columns(PageKey),
    Heights { seed: u32, lod: u32, x: i64, z: i64 },
}

impl PayloadKey {
    fn storage(self) -> PageStorage {
        match self {
            Self::Packed(_) => PageStorage::Packed,
            Self::Columns(_) | Self::Heights { .. } => PageStorage::Full,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadBuild {
    pub key: PageKey,
    pub payload: PagePayload,
    pub revision: u64,
    pub payload_word_offset: PayloadWordOffset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PayloadId(usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BuildSource {
    key: PageKey,
    payload: PagePayload,
    revision: u64,
}

impl BuildSource {
    fn from_page(page: ResidentPageDescription) -> Self {
        match page.payload {
            PagePayload::ProceduralHeights { .. } => Self {
                key: PageKey { y: 0, ..page.key },
                payload: page.payload,
                revision: 0,
            },
            PagePayload::PackedColumns | PagePayload::ColumnMasks => Self {
                key: page.key,
                payload: page.payload,
                revision: page.revision,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Allocation {
    references: usize,
    source: BuildSource,
}

#[derive(Default)]
struct ReferenceChange {
    removed: usize,
    added: usize,
    source: Option<BuildSource>,
}

pub(super) struct PayloadBudget<'a> {
    store: &'a PayloadStore,
    references: FastHashMap<PayloadKey, usize>,
    units: usize,
}

impl PayloadBudget<'_> {
    pub(super) fn used_units(&self) -> usize {
        self.units
    }

    pub(super) fn add(&mut self, page: ResidentPageDescription) {
        let key = page.payload.key(page.key);
        let references = self.references.entry(key).or_insert_with(|| {
            self.store.keys.get(&key).map_or(0, |id| {
                self.store.allocations[id.0].as_ref().unwrap().references
            })
        });
        if *references == 0 {
            self.units += page.payload.storage().units();
        }
        *references += 1;
    }

    pub(super) fn remove(&mut self, page: ResidentPageDescription) {
        let key = page.payload.key(page.key);
        let references = self.references.entry(key).or_insert_with(|| {
            self.store.keys.get(&key).map_or(0, |id| {
                self.store.allocations[id.0].as_ref().unwrap().references
            })
        });
        *references = references
            .checked_sub(1)
            .expect("Payload budgets remove an existing logical reference");
        if *references == 0 {
            self.units -= page.payload.storage().units();
        }
    }
}

/// Logical slots reference independent allocations. Only procedural heights may
/// have several owners; their build source does not depend on an owner's Y or revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PayloadStore {
    allocator: PayloadAllocator,
    owners: Vec<Option<PayloadId>>,
    allocations: Vec<Option<Allocation>>,
    keys: FastHashMap<PayloadKey, PayloadId>,
    free_ids: BTreeSet<PayloadId>,
    pending: BTreeSet<PayloadId>,
}

impl PayloadStore {
    pub(super) fn new(slab_count: usize) -> Self {
        Self {
            allocator: PayloadAllocator::new(slab_count),
            owners: Vec::new(),
            allocations: Vec::new(),
            keys: FastHashMap::with_hasher(FastBuildHasher),
            free_ids: BTreeSet::new(),
            pending: BTreeSet::new(),
        }
    }

    pub(super) fn free_units(&self) -> usize {
        self.allocator.free_units()
    }
    pub(super) fn grow(&mut self, new_slab_count: usize) -> bool {
        self.allocator.grow(new_slab_count)
    }
    pub(super) fn used_units(&self) -> usize {
        self.allocator.used_units()
    }

    pub(super) fn budget(&self) -> PayloadBudget<'_> {
        PayloadBudget {
            store: self,
            references: FastHashMap::with_hasher(FastBuildHasher),
            units: self.used_units(),
        }
    }

    pub(super) fn offset(&self, owner: usize) -> Option<PayloadWordOffset> {
        let id = self.owners.get(owner).copied().flatten()?;
        self.allocator.offset(id.0)
    }

    pub(super) fn contains_key(&self, key: PayloadKey) -> bool {
        self.keys.contains_key(&key)
    }

    /// Time complexity: O(B) expected for `B = pages.len()`.
    pub(super) fn additional_units(&self, pages: &[ResidentPageDescription]) -> usize {
        if pages.len() == 1 {
            let key = pages[0].payload.key(pages[0].key);
            return if self.contains_key(key) {
                0
            } else {
                key.storage().units()
            };
        }
        let mut final_pages = FastHashMap::with_capacity_and_hasher(pages.len(), FastBuildHasher);
        for page in pages {
            final_pages.insert(page.key, page.payload);
        }
        let mut seen = FastHashSet::with_capacity_and_hasher(final_pages.len(), FastBuildHasher);
        let mut total = 0;
        for (key, payload) in final_pages {
            let payload_key = payload.key(key);
            if !self.contains_key(payload_key) && seen.insert(payload_key) {
                total += payload_key.storage().units();
            }
        }
        total
    }

    pub(super) fn pending_build_count(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn take_builds(&mut self) -> Vec<PayloadBuild> {
        std::mem::take(&mut self.pending)
            .into_iter()
            .map(|id| {
                let source = self.allocations[id.0]
                    .as_ref()
                    .expect("Pending builds own an allocation")
                    .source;
                PayloadBuild {
                    key: source.key,
                    payload: source.payload,
                    revision: source.revision,
                    payload_word_offset: self
                        .allocator
                        .offset(id.0)
                        .expect("Build allocations own payload bytes"),
                }
            })
            .collect()
    }

    pub(super) fn insert(
        &mut self,
        pages: &[(usize, ResidentPageDescription)],
    ) -> Option<Vec<PayloadMove>> {
        if pages
            .iter()
            .any(|(owner, _)| self.owners.get(*owner).is_some_and(Option::is_some))
        {
            return None;
        }
        let updates: Vec<_> = pages
            .iter()
            .map(|(owner, page)| (*owner, Some(*page)))
            .collect();
        self.reconcile(&updates)
    }

    /// Apply final owner bindings atomically. Replacing every owner of a key
    /// retains its allocation when that key still has references in the final state.
    pub(super) fn reconcile(
        &mut self,
        updates: &[(usize, Option<ResidentPageDescription>)],
    ) -> Option<Vec<PayloadMove>> {
        let updates: BTreeMap<_, _> = updates.iter().copied().collect();
        let capacity = self.used_units() + self.free_units();
        if updates.keys().any(|owner| *owner >= capacity) {
            return None;
        }
        let mut changes = BTreeMap::<PayloadKey, ReferenceChange>::new();
        for (owner, page) in &updates {
            if let Some(id) = self.owners.get(*owner).copied().flatten() {
                let source = self.allocations[id.0]
                    .as_ref()
                    .expect("Owners reference live allocations")
                    .source;
                changes
                    .entry(source.payload.key(source.key))
                    .or_default()
                    .removed += 1;
            }
            if let Some(page) = page {
                let change = changes.entry(page.payload.key(page.key)).or_default();
                change.added += 1;
                change.source = Some(BuildSource::from_page(*page));
            }
        }

        // Resolve reference counts and the complete storage delta before mutation.
        // The raw allocator can then satisfy every request, including compaction.
        let mut resolved = Vec::with_capacity(changes.len());
        let mut released_units = 0usize;
        let mut requested_units = 0usize;
        for (key, change) in changes {
            let existing = self.keys.get(&key).copied();
            let old_references =
                existing.map_or(0, |id| self.allocations[id.0].as_ref().unwrap().references);
            let references = old_references
                .checked_sub(change.removed)?
                .checked_add(change.added)?;
            if references > 1 && !matches!(key, PayloadKey::Heights { .. }) {
                return None;
            }
            if existing.is_some() && references == 0 {
                released_units = released_units.checked_add(key.storage().units())?;
            } else if existing.is_none() && references != 0 {
                requested_units = requested_units.checked_add(key.storage().units())?;
            }
            resolved.push((key, references, change.source));
        }
        if requested_units > self.free_units().checked_add(released_units)? {
            return None;
        }

        for (key, references, _) in &resolved {
            if *references != 0 {
                continue;
            }
            if let Some(id) = self.keys.remove(key) {
                self.pending.remove(&id);
                self.allocations[id.0] = None;
                self.free_ids.insert(id);
                assert!(self.allocator.release(id.0));
            }
        }
        let mut allocations = Vec::new();
        for (key, references, source) in resolved {
            if references == 0 {
                continue;
            }
            if let Some(id) = self.keys.get(&key).copied() {
                let allocation = self.allocations[id.0].as_mut().unwrap();
                allocation.references = references;
                if let Some(source) = source
                    && allocation.source != source
                {
                    allocation.source = source;
                    self.pending.insert(id);
                }
            } else {
                let id = self.free_ids.pop_first().unwrap_or_else(|| {
                    let id = PayloadId(self.allocations.len());
                    self.allocations.push(None);
                    id
                });
                self.allocations[id.0] = Some(Allocation {
                    references,
                    source: source.expect("New allocations have a new owner"),
                });
                self.keys.insert(key, id);
                self.pending.insert(id);
                allocations.push((id.0, key.storage()));
            }
        }
        let moves = self
            .allocator
            .allocate(&allocations)
            .expect("Preflight supplies distinct available IDs and enough payload units");
        if let Some(owner) = updates
            .iter()
            .rev()
            .find_map(|(owner, page)| page.is_some().then_some(*owner))
        {
            self.owners.resize(self.owners.len().max(owner + 1), None);
        }
        for (owner, page) in updates {
            if let Some(binding) = self.owners.get_mut(owner) {
                *binding = page.map(|page| self.keys[&page.payload.key(page.key)]);
            }
        }
        Some(moves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gpu_data::layout::PAGE_WORD_COUNT, residency::ParentLink};

    fn page(x: i64, y: i64, payload: PagePayload) -> ResidentPageDescription {
        ResidentPageDescription {
            key: PageKey {
                lod: 1,
                x,
                y,
                z: -3,
            },
            payload,
            revision: 0,
            child_revisions: [0; 8],
            parent: ParentLink::default(),
        }
    }

    fn heights(x: i64, y: i64) -> ResidentPageDescription {
        page(x, y, PagePayload::ProceduralHeights { seed: 23 })
    }

    #[test]
    fn growth_preserves_aliases_reusable_ids_and_pending_builds() {
        let mut store = PayloadStore::new(3);
        let mut pages = vec![(0, heights(-7, -8)), (1, heights(-7, 9))];
        pages
            .extend((2..7).map(|owner| (owner, page(owner as i64, 0, PagePayload::PackedColumns))));
        pages.push((7, page(7, 0, PagePayload::ColumnMasks)));
        assert_eq!(store.insert(&pages), Some(vec![]));
        let reusable_id = store.owners[2].unwrap();
        assert_eq!(store.reconcile(&[(2, None)]), Some(vec![]));
        let previous = store.clone();
        assert!(store.grow(5));
        assert_eq!(store.owners, previous.owners);
        assert_eq!(store.allocations, previous.allocations);
        assert_eq!(store.keys, previous.keys);
        assert_eq!(store.free_ids, previous.free_ids);
        assert_eq!(store.pending, previous.pending);
        for owner in 0..8 {
            assert_eq!(store.offset(owner), previous.offset(owner));
        }
        assert_eq!(store.offset(0), store.offset(1));
        assert_eq!(store.free_units(), previous.free_units() + 10);
        let grown = store.clone();
        assert!(store.grow(5));
        assert_eq!(store, grown);
        assert_eq!(store.insert(&[(8, heights(-7, 30))]), Some(vec![]));
        assert_eq!(store.offset(8), store.offset(0));
        assert_eq!(store.pending_build_count(), previous.pending_build_count());
        assert_eq!(
            store.insert(&[
                (9, page(9, 0, PagePayload::ColumnMasks)),
                (10, page(10, 0, PagePayload::PackedColumns)),
            ]),
            Some(vec![])
        );
        assert_eq!(store.owners[10], Some(reusable_id));
        let builds = store.take_builds();
        assert_eq!(builds.len(), previous.pending_build_count() + 2);
        let offsets: BTreeSet<_> = builds
            .iter()
            .map(|build| build.payload_word_offset.word())
            .collect();
        assert_eq!(offsets.len(), builds.len());
        assert_eq!(
            builds
                .iter()
                .filter(|build| matches!(build.payload, PagePayload::ProceduralHeights { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn growth_rejection_preserves_store_references_and_build_queue() {
        let mut store = PayloadStore::new(2);
        assert_eq!(
            store.insert(&[(0, heights(1, 0)), (1, heights(1, 1))]),
            Some(vec![])
        );
        let previous = store.clone();
        for count in [1, usize::MAX, u32::MAX as usize / PAGE_WORD_COUNT + 1] {
            assert!(!store.grow(count));
            assert_eq!(store, previous);
        }
    }

    #[test]
    fn height_aliases_use_one_allocation_and_one_canonical_build() {
        let mut store = PayloadStore::new(1);
        let first = heights(-7, -8);
        let mut second = heights(-7, 9);
        second.revision = 42;
        assert_eq!(store.additional_units(&[first, second]), 5);
        assert_eq!(store.insert(&[(0, first), (1, second)]), Some(vec![]));
        assert_eq!(store.used_units(), 5);
        assert_eq!(store.free_units(), 0);
        assert_eq!(store.offset(0), store.offset(1));
        assert_eq!(store.pending_build_count(), 1);
        let builds = store.take_builds();
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].key, PageKey { y: 0, ..first.key });
        assert_eq!(builds[0].revision, 0);
        assert_eq!(builds[0].payload, first.payload);
        assert_eq!(Some(builds[0].payload_word_offset), store.offset(1));
        assert!(store.take_builds().is_empty());
        assert_eq!(store.additional_units(&[heights(-7, 30)]), 0);
        assert_eq!(store.insert(&[(2, heights(-7, 30))]), Some(vec![]));
        assert_eq!(store.pending_build_count(), 0);
    }

    #[test]
    fn sharing_key_preserves_seed_lod_and_full_width_coordinates() {
        let mut store = PayloadStore::new(6);
        let first = heights(i64::from(i32::MAX) + 1, -1);
        let mut pages = [first; 6];
        pages[1].payload = PagePayload::ProceduralHeights { seed: 24 };
        pages[2].key.lod += 1;
        pages[3].key.x = i64::from(i32::MIN);
        pages[4].key.z -= 1;
        pages[5].key.x = -first.key.x - 1;
        let insertions: Vec<_> = pages.into_iter().enumerate().collect();
        store.insert(&insertions).unwrap();
        let offsets: BTreeSet<_> = (0..6)
            .map(|slot| store.offset(slot).unwrap().word())
            .collect();
        assert_eq!(offsets.len(), 6);
        assert_eq!(store.pending_build_count(), 6);
    }

    #[test]
    fn evicting_original_owner_and_reusing_its_slot_preserves_alias() {
        let mut store = PayloadStore::new(2);
        store
            .insert(&[(0, heights(2, 0)), (1, heights(2, 1))])
            .unwrap();
        let shared_offset = store.offset(0);
        store.reconcile(&[(0, None)]).unwrap();
        assert_eq!(store.used_units(), 5);
        store
            .insert(&[(0, page(5, 0, PagePayload::PackedColumns))])
            .unwrap();
        assert_eq!(store.offset(1), shared_offset);
        assert_ne!(store.offset(0), shared_offset);
        let builds = store.take_builds();
        assert_eq!(builds.len(), 2);
        assert!(builds.iter().any(|build| build.key == heights(2, 0).key));
        store.reconcile(&[(1, None)]).unwrap();
        assert_eq!(store.used_units(), 1);
        assert!(!store.contains_key(heights(2, 0).payload.key(heights(2, 0).key)));
    }

    #[test]
    fn replacing_all_references_preserves_allocation_without_rebuilding() {
        let mut store = PayloadStore::new(1);
        store
            .insert(&[(0, heights(2, 4)), (1, heights(2, 5))])
            .unwrap();
        let offset = store.offset(0);
        let id = store.owners[0];
        store.take_builds();
        assert_eq!(
            store.reconcile(&[
                (0, None),
                (1, None),
                (2, Some(heights(2, 7))),
                (3, Some(heights(2, 8))),
            ]),
            Some(vec![])
        );
        assert_eq!(store.offset(2), offset);
        assert_eq!(store.offset(3), offset);
        assert_eq!(store.owners[2], id);
        assert_eq!(store.pending_build_count(), 0);
    }

    #[test]
    fn edits_detach_and_reverts_rejoin_even_with_newer_revision() {
        let mut store = PayloadStore::new(2);
        let original = heights(2, 0);
        store.insert(&[(0, original), (1, heights(2, 1))]).unwrap();
        let shared_offset = store.offset(0);
        store.take_builds();
        let edited = ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            revision: 1,
            ..original
        };
        store.reconcile(&[(0, Some(edited))]).unwrap();
        assert_eq!(store.used_units(), 10);
        assert_eq!(store.offset(1), shared_offset);
        assert_ne!(store.offset(0), shared_offset);
        let builds = store.take_builds();
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].key, original.key);
        assert_eq!(builds[0].revision, 1);
        assert_eq!(builds[0].payload, PagePayload::ColumnMasks);
        store
            .reconcile(&[(
                0,
                Some(ResidentPageDescription {
                    revision: 2,
                    ..original
                }),
            )])
            .unwrap();
        assert_eq!(store.used_units(), 5);
        assert_eq!(store.offset(0), shared_offset);
        assert_eq!(store.pending_build_count(), 0);
    }

    #[test]
    fn private_revision_rebuilds_once_at_the_existing_offset() {
        let mut store = PayloadStore::new(1);
        let original = page(4, 9, PagePayload::PackedColumns);
        store.insert(&[(0, original)]).unwrap();
        let offset = store.offset(0);
        store.take_builds();
        store
            .reconcile(&[(
                0,
                Some(ResidentPageDescription {
                    revision: 3,
                    ..original
                }),
            )])
            .unwrap();
        store
            .reconcile(&[(
                0,
                Some(ResidentPageDescription {
                    revision: 4,
                    ..original
                }),
            )])
            .unwrap();
        let builds = store.take_builds();
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].revision, 4);
        assert_eq!(builds[0].key, original.key);
        assert_eq!(Some(builds[0].payload_word_offset), offset);
        store
            .reconcile(&[(
                0,
                Some(ResidentPageDescription {
                    revision: 4,
                    ..original
                }),
            )])
            .unwrap();
        assert!(store.take_builds().is_empty());
    }

    #[test]
    fn moving_private_owner_compares_revision_with_retained_allocation() {
        let mut store = PayloadStore::new(1);
        let first = page(1, 0, PagePayload::PackedColumns);
        let second = ResidentPageDescription {
            revision: 2,
            ..page(2, 0, PagePayload::PackedColumns)
        };
        store.insert(&[(0, first), (1, second)]).unwrap();
        let offset = store.offset(0);
        store.take_builds();
        store
            .reconcile(&[
                (0, None),
                (
                    1,
                    Some(ResidentPageDescription {
                        revision: 2,
                        ..first
                    }),
                ),
            ])
            .unwrap();
        assert_eq!(store.offset(1), offset);
        let builds = store.take_builds();
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].key, first.key);
        assert_eq!(builds[0].revision, 2);
        assert_eq!(Some(builds[0].payload_word_offset), offset);
    }

    #[test]
    fn rejected_transactions_leave_allocations_and_builds_unchanged() {
        let mut store = PayloadStore::new(1);
        let original = page(4, 9, PagePayload::PackedColumns);
        store.insert(&[(0, original)]).unwrap();
        let before = store.clone();
        assert_eq!(store.insert(&[(0, heights(2, 0))]), None);
        assert_eq!(store, before);
        assert_eq!(store.reconcile(&[(1, Some(heights(2, 0)))]), None);
        assert_eq!(store, before);
        assert_eq!(
            store.reconcile(&[(0, None), (usize::MAX, Some(original))]),
            None
        );
        assert_eq!(store, before);
        assert_eq!(store.reconcile(&[(1, Some(original))]), None);
        assert_eq!(store, before);
        assert_eq!(store.offset(usize::MAX), None);
    }

    #[test]
    fn duplicate_updates_use_last_description_and_id_reuse_drops_stale_build() {
        let mut store = PayloadStore::new(1);
        let first = heights(2, 0);
        let second = page(3, 4, PagePayload::PackedColumns);
        let revised = ResidentPageDescription {
            revision: 2,
            ..second
        };
        assert_eq!(
            store.additional_units(&[
                first,
                ResidentPageDescription {
                    payload: PagePayload::PackedColumns,
                    ..first
                }
            ]),
            1
        );
        store.insert(&[(0, first)]).unwrap();
        let original_id = store.owners[0];
        store
            .reconcile(&[
                (0, Some(first)),
                (0, None),
                (1, Some(second)),
                (1, Some(revised)),
            ])
            .unwrap();
        assert_eq!(store.offset(0), None);
        assert_eq!(store.owners[1], original_id);
        let builds = store.take_builds();
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].key, second.key);
        assert_eq!(builds[0].revision, 2);
    }

    #[test]
    fn builds_use_final_offsets_after_compaction_and_survivor_bytes_are_preserved() {
        let mut store = PayloadStore::new(3);
        let insertions: Vec<_> = (0..15)
            .map(|slot| (slot, page(slot as i64, 0, PagePayload::PackedColumns)))
            .collect();
        store.insert(&insertions).unwrap();
        let mut words = vec![0; 3 * PAGE_WORD_COUNT];
        for slot in 0..15 {
            let begin = store.offset(slot).unwrap().word() as usize;
            words[begin..begin + crate::gpu_data::layout::PACKED_PAGE_WORD_COUNT].fill(slot + 1);
        }
        store.take_builds();
        let removals: Vec<_> = [0, 1, 5, 6, 10].map(|slot| (slot, None)).into();
        store.reconcile(&removals).unwrap();
        let pending = ResidentPageDescription {
            revision: 2,
            ..insertions[2].1
        };
        store.reconcile(&[(2, Some(pending))]).unwrap();
        let before = store.offset(2);
        let moves = store
            .insert(&[(0, heights(17, 8)), (1, heights(17, 9))])
            .unwrap();
        assert!(!moves.is_empty());
        for movement in moves {
            let source = movement.source_word as usize;
            words.copy_within(
                source..source + movement.word_count as usize,
                movement.destination_word as usize,
            );
        }
        assert_ne!(store.offset(2), before);
        let builds = store.take_builds();
        assert_eq!(builds.len(), 2);
        let private = builds
            .iter()
            .find(|build| build.key == pending.key)
            .unwrap();
        assert_eq!(Some(private.payload_word_offset), store.offset(2));
        assert_eq!(
            builds
                .iter()
                .map(|build| build.payload_word_offset.word())
                .collect::<BTreeSet<_>>()
                .len(),
            2
        );
        let full_offset = store.offset(0).unwrap().word() as usize;
        words[full_offset..full_offset + PAGE_WORD_COUNT].fill(99);
        for slot in 0..15 {
            if [0, 1, 5, 6, 10].contains(&slot) {
                continue;
            }
            let begin = store.offset(slot).unwrap().word() as usize;
            assert!(
                words[begin..begin + crate::gpu_data::layout::PACKED_PAGE_WORD_COUNT]
                    .iter()
                    .all(|word| *word == slot + 1)
            );
        }
        assert_eq!(store.offset(0), store.offset(1));
    }
}
