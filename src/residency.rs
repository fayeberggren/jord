use crate::{
    gpu_data::{PAGE_BYTES, layout::PACKED_PAGES_PER_SLAB},
    voxel_hierarchy::{MAXIMUM_LOD, PageKey, child_page_keys, page_bounds},
};
pub mod payload;
mod payload_store;
pub use payload::{PageStorage, PayloadMove, PayloadWordOffset};
use payload_store::PayloadStore;
pub use payload_store::{PagePayload, PayloadBuild};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidencyConfig {
    pub resident_page_capacity: usize,
    pub payload_slab_capacity: usize,
    pub request_capacity: usize,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct ResidencyFocus {
    pub voxel_x: f64,
    pub voxel_z: f64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParentLink {
    pub parent: Option<PageKey>,
    pub child_ordinal: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentPageDescription {
    pub key: PageKey,
    pub payload: PagePayload,
    pub revision: u64,
    pub child_revisions: [u64; 8],
    pub parent: ParentLink,
}
#[derive(Clone, Copy, Debug)]
pub struct PageTableEntry {
    pub key: PageKey,
    pub revision: u64,
    pub resident_slot: usize,
    pub payload_word_offset: PayloadWordOffset,
    pub parent_slot: Option<usize>,
    pub child_slots: [Option<usize>; 8],
}
#[derive(Clone)]
struct ResidentPage {
    description: ResidentPageDescription,
    resident_slot: usize,
    parent_slot: Option<usize>,
    last_touched: u64,
}
#[derive(Clone, Copy, Debug)]
struct EvictionRank {
    last_touched: u64,
    root: bool,
    distance: f64,
    key: PageKey,
}
impl PartialEq for EvictionRank {
    fn eq(&self, b: &Self) -> bool {
        self.cmp(b) == Ordering::Equal
    }
}
impl Eq for EvictionRank {}
impl PartialOrd for EvictionRank {
    fn partial_cmp(&self, b: &Self) -> Option<Ordering> {
        Some(self.cmp(b))
    }
}
impl Ord for EvictionRank {
    fn cmp(&self, b: &Self) -> Ordering {
        self.root
            .cmp(&b.root)
            .then_with(|| b.distance.total_cmp(&self.distance))
            .then_with(|| b.key.lod.cmp(&self.key.lod))
            .then_with(|| self.last_touched.cmp(&b.last_touched))
            .then_with(|| b.key.cmp(&self.key))
    }
}
pub struct ResidencyCache {
    config: ResidencyConfig,
    focus: ResidencyFocus,
    resident: BTreeMap<PageKey, ResidentPage>,
    payload: PayloadStore,
    payload_moves: Vec<Vec<PayloadMove>>,
    next_slot: usize,
    free_slots: BTreeSet<usize>,
    requests: BTreeSet<PageKey>,
    ordered_requests: Vec<PageKey>,
    next_request: usize,
    retired_touches: BTreeMap<PageKey, u64>,
    // Touches may raise the true minimum, leaving this conservative bound valid.
    worst_leaf: Option<EvictionRank>,
    frame: u64,
    table_revision: u64,
}
impl ResidencyCache {
    pub fn new(config: ResidencyConfig) -> Self {
        assert!(
            config.resident_page_capacity > 0
                && config.request_capacity > 0
                && config.payload_slab_capacity > 0
        );
        let payload_units = config
            .payload_slab_capacity
            .checked_mul(PACKED_PAGES_PER_SLAB)
            .expect("Payload unit capacity overflow");
        assert!(config.resident_page_capacity <= payload_units);
        config
            .payload_slab_capacity
            .checked_mul(PAGE_BYTES)
            .expect("Page pool byte overflow");
        Self {
            config,
            focus: Default::default(),
            resident: BTreeMap::new(),
            payload: PayloadStore::new(config.payload_slab_capacity),
            payload_moves: Vec::new(),
            next_slot: 0,
            free_slots: BTreeSet::new(),
            requests: BTreeSet::new(),
            ordered_requests: Vec::new(),
            next_request: 0,
            retired_touches: BTreeMap::new(),
            worst_leaf: None,
            frame: 0,
            table_revision: 0,
        }
    }
    pub fn pool_byte_budget(&self) -> usize {
        self.config.payload_slab_capacity * PAGE_BYTES
    }
    pub fn config(&self) -> ResidencyConfig {
        self.config
    }
    pub fn used_payload_units(&self) -> usize {
        self.payload.used_units()
    }
    pub fn grow(&mut self, new_config: ResidencyConfig) -> bool {
        let Some(payload_units) = new_config
            .payload_slab_capacity
            .checked_mul(PACKED_PAGES_PER_SLAB)
        else {
            return false;
        };
        if new_config.resident_page_capacity < self.config.resident_page_capacity
            || new_config.payload_slab_capacity < self.config.payload_slab_capacity
            || new_config.request_capacity < self.config.request_capacity
            || new_config.resident_page_capacity > payload_units
            || new_config
                .payload_slab_capacity
                .checked_mul(PAGE_BYTES)
                .is_none()
        {
            return false;
        }
        if !self.payload.grow(new_config.payload_slab_capacity) {
            return false;
        }
        self.config = new_config;
        true
    }
    pub fn capacity(&self) -> usize {
        self.config.resident_page_capacity
    }
    pub fn resident_count(&self) -> usize {
        self.resident.len()
    }
    pub fn request_count(&self) -> usize {
        self.requests.len()
    }
    pub fn table_revision(&self) -> u64 {
        self.table_revision
    }
    pub fn contains(&self, key: PageKey) -> bool {
        self.resident.contains_key(&key)
    }
    pub fn resident_slot(&self, key: PageKey) -> Option<usize> {
        self.resident.get(&key).map(|p| p.resident_slot)
    }
    pub fn payload_word_offset(&self, key: PageKey) -> Option<PayloadWordOffset> {
        self.payload.offset(self.resident_slot(key)?)
    }
    pub fn revision(&self, key: PageKey) -> Option<u64> {
        self.resident
            .get(&key)
            .map(|page| page.description.revision)
    }
    pub fn take_payload_moves(&mut self) -> Vec<Vec<PayloadMove>> {
        std::mem::take(&mut self.payload_moves)
    }
    pub fn pending_payload_build_count(&self) -> usize {
        self.payload.pending_build_count()
    }
    /// Drain after all admissions so each unique build uses its final payload address.
    pub fn take_payload_builds(&mut self) -> Vec<PayloadBuild> {
        self.payload.take_builds()
    }
    pub fn best_resident_ancestor(&self, mut key: PageKey) -> Option<PageKey> {
        loop {
            if self.contains(key) {
                return Some(key);
            }
            if key.lod >= MAXIMUM_LOD {
                return None;
            }
            key = key.parent();
        }
    }
    pub fn begin_frame(&mut self, focus: ResidencyFocus) {
        assert!(focus.voxel_x.is_finite() && focus.voxel_z.is_finite());
        if self.focus.voxel_x != focus.voxel_x || self.focus.voxel_z != focus.voxel_z {
            self.worst_leaf = None;
        }
        self.focus = focus;
        self.requests.clear();
        self.ordered_requests.clear();
        self.next_request = 0;
        self.frame += 1;
        // Reinserted pages already own their timestamp. Only the same frame
        // may reuse the age of an evicted page.
        self.retired_touches.clear();
    }
    pub fn touch(&mut self, key: PageKey) {
        if let Some(page) = self.resident.get_mut(&key) {
            page.last_touched = self.frame;
            // Touches only raise eviction ranks. The cached leaf rank remains
            // a lower bound until the focus or resident hierarchy changes.
        }
    }
    fn distance(&self, key: PageKey) -> f64 {
        let b = page_bounds(key);
        let x = self.focus.voxel_x
            - self
                .focus
                .voxel_x
                .clamp(b.minimum.x as f64, b.maximum.x as f64);
        let z = self.focus.voxel_z
            - self
                .focus
                .voxel_z
                .clamp(b.minimum.z as f64, b.maximum.z as f64);
        x * x + z * z
    }
    fn request_order(&self, a: PageKey, b: PageKey) -> Ordering {
        self.distance(a)
            .total_cmp(&self.distance(b))
            .then(a.cmp(&b))
    }
    pub fn submit_request(&mut self, key: PageKey) {
        if self.requests.contains(&key) {
            return;
        }
        self.ordered_requests.clear();
        self.next_request = 0;
        if self.requests.len() < self.config.request_capacity {
            self.requests.insert(key);
            return;
        }
        if let Some(worst) = self
            .requests
            .iter()
            .copied()
            .max_by(|a, b| self.request_order(*a, *b))
            && self.request_order(key, worst) == Ordering::Less
        {
            self.requests.remove(&worst);
            self.requests.insert(key);
        }
    }
    pub fn take_generation_jobs(&mut self, maximum: usize) -> Vec<PageKey> {
        if self.ordered_requests.is_empty() {
            let mut ranked: Vec<_> = self
                .requests
                .iter()
                .map(|k| (self.distance(*k), *k))
                .collect();
            ranked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            self.ordered_requests = ranked.into_iter().map(|(_, k)| k).collect();
            self.next_request = 0;
        }
        let count = maximum.min(self.ordered_requests.len() - self.next_request);
        let result = self.ordered_requests[self.next_request..self.next_request + count].to_vec();
        self.next_request += count;
        for k in &result {
            self.requests.remove(k);
        }
        result
    }
    fn link_valid(page: &ResidentPage, pages: &BTreeMap<PageKey, ResidentPage>) -> bool {
        let d = &page.description;
        let Some(parent) = d.parent.parent else {
            return true;
        };
        let Some(p) = pages.get(&parent) else {
            return false;
        };
        let ordinal = d.parent.child_ordinal as usize;
        parent.lod > 0
            && ordinal < 8
            && child_page_keys(parent)[ordinal] == d.key
            && p.description.child_revisions[ordinal] == d.revision
    }
    pub fn page_table_is_revision_consistent(&self) -> bool {
        self.resident
            .values()
            .all(|p| Self::link_valid(p, &self.resident))
    }
    fn eviction_rank(
        &self,
        description: &ResidentPageDescription,
        last_touched: u64,
    ) -> EvictionRank {
        let key = description.key;
        EvictionRank {
            key,
            root: description.parent.parent.is_none(),
            distance: self.distance(key),
            last_touched,
        }
    }
    fn rejects_entire_batch(&mut self, pages: &[ResidentPageDescription]) -> bool {
        if (self.resident.len() != self.capacity()
            && pages.iter().any(|page| {
                self.payload.contains_key(page.payload.key(page.key))
                    || page.payload.storage().units() <= self.payload.free_units()
            }))
            || pages
                .iter()
                .any(|d| self.contains(d.key) || d.parent.parent.is_some_and(|p| !self.contains(p)))
        {
            return false;
        }
        let worst = match self.worst_leaf {
            Some(rank) => rank,
            None => {
                let parents: BTreeSet<_> = self
                    .resident
                    .values()
                    .filter_map(|p| p.description.parent.parent)
                    .collect();
                let rank = self
                    .resident
                    .iter()
                    .filter(|(key, _)| !parents.contains(key))
                    .map(|(_, p)| self.eviction_rank(&p.description, p.last_touched))
                    .min()
                    .expect("A nonempty resident hierarchy has a leaf");
                self.worst_leaf = Some(rank);
                rank
            }
        };
        // Each incoming page is a leaf whose parent is already resident. If
        // all rank below every old leaf, eviction removes only incoming pages.
        // New children can protect old leaves, which only tightens this bound.
        pages.iter().all(|d| {
            self.eviction_rank(d, self.retired_touches.get(&d.key).copied().unwrap_or(0)) < worst
        })
    }
    fn update(&mut self, pages: &[ResidentPageDescription], require_all: bool) -> bool {
        if pages.iter().all(|d| {
            self.resident
                .get(&d.key)
                .is_some_and(|p| p.description == *d)
        }) {
            return true;
        }
        if pages.len() <= self.capacity() - self.resident.len()
            && pages.iter().all(|d| !self.contains(d.key))
            && self.payload.additional_units(pages) <= self.payload.free_units()
        {
            return self.insert_new_pages(pages);
        }
        self.replace_pages(pages, require_all)
    }
    fn insert_new_pages(&mut self, pages: &[ResidentPageDescription]) -> bool {
        let additions: BTreeMap<_, _> = pages.iter().map(|d| (d.key, *d)).collect();
        // Byte-pressure eviction can leave holes before metadata is full.
        // Keep existing metadata identities and reuse holes before advancing.
        let slots: Vec<_> = self
            .free_slots
            .iter()
            .copied()
            .chain(self.next_slot..self.capacity())
            .take(additions.len())
            .collect();
        assert_eq!(slots.len(), additions.len());
        for ((key, description), slot) in additions.iter().zip(&slots) {
            self.resident.insert(
                *key,
                ResidentPage {
                    description: *description,
                    resident_slot: *slot,
                    parent_slot: None,
                    last_touched: self.retired_touches.get(key).copied().unwrap_or(0),
                },
            );
        }
        // Validate the whole batch after insertion, including parents supplied
        // in this batch. No reader can observe it through this exclusive borrow.
        if additions
            .keys()
            .any(|key| !Self::link_valid(&self.resident[key], &self.resident))
        {
            for key in additions.keys() {
                self.resident.remove(key);
            }
            return false;
        }
        let owners: Vec<_> = additions
            .values()
            .zip(&slots)
            .map(|(description, slot)| (*slot, *description))
            .collect();
        let Some(moves) = self.payload.insert(&owners) else {
            for key in additions.keys() {
                self.resident.remove(key);
            }
            return false;
        };
        for slot in slots {
            self.free_slots.remove(&slot);
            self.next_slot = self.next_slot.max(slot + 1);
        }
        if !moves.is_empty() {
            self.payload_moves.push(moves);
        }
        Self::refresh_parent_slots(&mut self.resident, additions.keys().copied());
        self.worst_leaf = None;
        self.advance_table_revision();
        true
    }
    fn advance_table_revision(&mut self) {
        self.table_revision = self
            .table_revision
            .checked_add(1)
            .expect("Resident table revision exhausted");
    }
    fn refresh_parent_slots(
        resident: &mut BTreeMap<PageKey, ResidentPage>,
        changed: impl IntoIterator<Item = PageKey>,
    ) {
        // Surviving pages keep their physical slot, and a parent cannot be
        // evicted while it has resident children. Only changed links need work.
        for key in changed {
            let Some(page) = resident.get(&key) else {
                continue;
            };
            let parent_slot = page
                .description
                .parent
                .parent
                .map(|parent| resident[&parent].resident_slot);
            resident.get_mut(&key).unwrap().parent_slot = parent_slot;
        }
    }
    fn replace_pages(&mut self, pages: &[ResidentPageDescription], require_all: bool) -> bool {
        // Small regression fixtures check each step against a full-pool oracle.
        // Full-size GPU and timing tests must exercise the production-cost path.
        #[cfg(test)]
        let audit_full_pool = self.capacity() <= 4096;
        let mut proposed = self.resident.clone();
        let mut retired = Vec::new();
        let mut evicted_slots = Vec::new();
        let protected: BTreeSet<_> = if require_all {
            pages.iter().map(|p| p.key).collect()
        } else {
            BTreeSet::new()
        };
        for d in pages {
            proposed
                .entry(d.key)
                .and_modify(|p| p.description = *d)
                .or_insert(ResidentPage {
                    description: *d,
                    resident_slot: self.config.resident_page_capacity,
                    parent_slot: None,
                    last_touched: self.retired_touches.get(&d.key).copied().unwrap_or(0),
                });
        }
        let maximum_units = self.config.payload_slab_capacity * PACKED_PAGES_PER_SLAB;
        let changed_keys: BTreeSet<_> = pages.iter().map(|page| page.key).collect();
        let mut payload_budget = self.payload.budget();
        for key in &changed_keys {
            if let Some(previous) = self.resident.get(key) {
                payload_budget.remove(previous.description);
            }
            payload_budget.add(proposed[key].description);
        }
        #[cfg(test)]
        if audit_full_pool {
            assert_eq!(
                payload_budget.used_units(),
                tests::full_pool_payload_units(&proposed),
                "Incremental payload budget differs from the full-pool census"
            );
        }
        let mut leaf_bound = None;
        if proposed.len() > self.config.resident_page_capacity
            || payload_budget.used_units() > maximum_units
        {
            let mut counts: BTreeMap<_, usize> = proposed.keys().map(|k| (*k, 0)).collect();
            for p in proposed.values() {
                if let Some(parent) = p.description.parent.parent
                    && let Some(n) = counts.get_mut(&parent)
                {
                    *n += 1;
                }
            }
            let mut leaves: BTreeSet<_> = proposed
                .iter()
                .filter(|(k, _)| counts[k] == 0 && !protected.contains(k))
                .map(|(_, p)| self.eviction_rank(&p.description, p.last_touched))
                .collect();
            while proposed.len() > self.config.resident_page_capacity
                || payload_budget.used_units() > maximum_units
            {
                let Some(eviction) = leaves.pop_first() else {
                    return false;
                };
                let removed = proposed
                    .remove(&eviction.key)
                    .expect("Eviction candidate must be resident");
                if removed.resident_slot < self.capacity() {
                    evicted_slots.push(removed.resident_slot);
                }
                payload_budget.remove(removed.description);
                #[cfg(test)]
                if audit_full_pool {
                    assert_eq!(
                        payload_budget.used_units(),
                        tests::full_pool_payload_units(&proposed),
                        "Eviction payload budget differs from the full-pool census"
                    );
                }
                if removed.last_touched != 0 {
                    retired.push((eviction.key, removed.last_touched));
                }
                counts.remove(&eviction.key);
                if let Some(parent) = removed.description.parent.parent
                    && let Some(n) = counts.get_mut(&parent)
                {
                    *n -= 1;
                    if *n == 0 && !protected.contains(&parent) {
                        let p = &proposed[&parent];
                        leaves.insert(self.eviction_rank(&p.description, p.last_touched));
                    }
                }
            }
            if !require_all {
                // Without protected pages, this index includes every retained leaf.
                leaf_bound = leaves.first().copied();
            }
        }
        for d in pages {
            if let Some(changed) = proposed.get(&d.key) {
                if !Self::link_valid(changed, &proposed) {
                    return false;
                }
                if d.key.lod > 0 {
                    for child in child_page_keys(d.key) {
                        if proposed
                            .get(&child)
                            .is_some_and(|p| !Self::link_valid(p, &proposed))
                        {
                            return false;
                        }
                    }
                }
            }
        }
        let mut used = vec![false; self.config.resident_page_capacity];
        for page in proposed.values() {
            if page.resident_slot < used.len() {
                used[page.resident_slot] = true;
            }
        }
        let mut next = 0;
        for page in proposed.values_mut() {
            if page.resident_slot < used.len() {
                continue;
            }
            while next < used.len() && used[next] {
                next += 1;
            }
            if next == used.len() {
                return false;
            }
            page.resident_slot = next;
            used[next] = true;
        }
        Self::refresh_parent_slots(&mut proposed, pages.iter().map(|page| page.key));
        let table_changed = !evicted_slots.is_empty()
            || pages.iter().any(|description| {
                proposed.get(&description.key).is_some_and(|next| {
                    self.resident
                        .get(&description.key)
                        .is_none_or(|previous| previous.description != next.description)
                })
            });
        // A failed hierarchy/revision transaction cannot release live payloads.
        // Reconcile final references together so replacing the final old sharer
        // does not discard a payload still needed by a new logical page.
        let mut changes: BTreeMap<_, _> =
            evicted_slots.into_iter().map(|slot| (slot, None)).collect();
        // Compare final descriptions so duplicate inputs keep last-wins semantics.
        for key in &changed_keys {
            if let Some(page) = proposed.get(key) {
                changes.insert(page.resident_slot, Some(page.description));
            }
        }
        let changes: Vec<_> = changes.into_iter().collect();
        #[cfg(test)]
        let reference =
            audit_full_pool.then(|| tests::full_pool_payload_reference(self, &proposed));
        // Reconciliation rejects invalid reference or capacity changes before
        // mutation. All hierarchy checks are complete, so the store can commit
        // directly without cloning allocations belonging to unchanged pages.
        let moves = self.payload.reconcile(&changes);
        #[cfg(test)]
        if let Some((reference_payload, reference_moves)) = reference {
            assert_eq!(
                self.payload, reference_payload,
                "Payload allocation differs from full-pool reconciliation"
            );
            assert_eq!(
                moves, reference_moves,
                "Payload copies differ from full-pool reconciliation"
            );
        }
        let Some(moves) = moves else {
            return false;
        };
        self.next_slot = self.next_slot.max(
            proposed
                .values()
                .map(|page| page.resident_slot + 1)
                .max()
                .unwrap_or(0),
        );
        self.free_slots = (0..self.next_slot).filter(|slot| !used[*slot]).collect();
        self.resident = proposed;
        if !moves.is_empty() {
            self.payload_moves.push(moves);
        }
        self.retired_touches.extend(retired);
        self.worst_leaf = leaf_bound;
        if table_changed {
            self.advance_table_revision();
        }
        true
    }
    pub fn publish(&mut self, pages: &[ResidentPageDescription]) -> bool {
        self.update(pages, true)
    }
    pub fn admit(&mut self, pages: &[ResidentPageDescription]) -> Vec<PageKey> {
        if pages.is_empty() || self.rejects_entire_batch(pages) || !self.update(pages, false) {
            return Vec::new();
        }
        pages
            .iter()
            .filter(|p| self.contains(p.key))
            .map(|p| p.key)
            .collect()
    }
    pub fn page_table(&self) -> Vec<PageTableEntry> {
        let mut slot_to_index = vec![usize::MAX; self.resident.len()];
        let mut table: Vec<_> = self
            .resident
            .iter()
            .enumerate()
            .map(|(i, (key, p))| {
                if slot_to_index.len() <= p.resident_slot {
                    assert!(p.resident_slot < self.config.resident_page_capacity);
                    slot_to_index.resize(p.resident_slot + 1, usize::MAX);
                }
                slot_to_index[p.resident_slot] = i;
                PageTableEntry {
                    key: *key,
                    revision: p.description.revision,
                    resident_slot: p.resident_slot,
                    payload_word_offset: self
                        .payload
                        .offset(p.resident_slot)
                        .expect("Resident pages own payload storage"),
                    parent_slot: p.parent_slot,
                    child_slots: [None; 8],
                }
            })
            .collect();
        for p in self.resident.values() {
            if let Some(parent_slot) = p.parent_slot {
                table[slot_to_index[parent_slot]].child_slots
                    [p.description.parent.child_ordinal as usize] = Some(p.resident_slot);
            }
        }
        table
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn full_pool_payload_units(pages: &BTreeMap<PageKey, ResidentPage>) -> usize {
        pages
            .values()
            .map(|page| {
                let d = page.description;
                (d.payload.key(d.key), d.payload.storage().units())
            })
            .collect::<BTreeMap<_, _>>()
            .values()
            .sum()
    }

    pub(super) fn full_pool_payload_reference(
        cache: &ResidencyCache,
        proposed: &BTreeMap<PageKey, ResidentPage>,
    ) -> (PayloadStore, Option<Vec<PayloadMove>>) {
        let mut payload = cache.payload.clone();
        // Independently derive the complete final owner map. Production only
        // reconciles evicted slots and the batch's final changed descriptions.
        let mut owners: BTreeMap<_, _> = cache
            .resident
            .values()
            .map(|page| (page.resident_slot, None))
            .collect();
        for page in proposed.values() {
            owners.insert(page.resident_slot, Some(page.description));
        }
        let moves = payload.reconcile(&owners.into_iter().collect::<Vec<_>>());
        (payload, moves)
    }

    #[test]
    fn growth_preserves_compaction_links_queues_and_sparse_slot_reuse() {
        let config = ResidencyConfig {
            resident_page_capacity: 15,
            payload_slab_capacity: 3,
            request_capacity: 24,
        };
        let mut cache = ResidencyCache::new(config);
        let describe = |key, parent| ResidentPageDescription {
            key,
            payload: PagePayload::PackedColumns,
            revision: 1,
            child_revisions: [1; 8],
            parent,
        };
        let parent = describe(
            PageKey {
                lod: 1,
                x: 0,
                y: 0,
                z: 0,
            },
            ParentLink::default(),
        );
        let child = describe(
            child_page_keys(parent.key)[0],
            ParentLink {
                parent: Some(parent.key),
                child_ordinal: 0,
            },
        );
        let mut pages: Vec<_> = (1..14)
            .map(|x| {
                describe(
                    PageKey {
                        lod: 0,
                        x,
                        y: 0,
                        z: 0,
                    },
                    ParentLink::default(),
                )
            })
            .collect();
        pages.extend([parent, child]);
        assert!(cache.publish(&pages));
        let full_child = ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            ..child
        };
        assert!(cache.publish(&[full_child]));
        assert!(
            !cache.payload_moves.is_empty(),
            "Exercise outstanding compaction copies"
        );
        assert!(cache.resident_count() < cache.next_slot);
        assert!(!cache.free_slots.is_empty());
        cache.begin_frame(ResidencyFocus::default());
        cache.touch(parent.key);
        cache.touch(child.key);
        let candidate = describe(
            child_page_keys(parent.key)[4],
            ParentLink {
                parent: Some(parent.key),
                child_ordinal: 4,
            },
        );
        assert!(cache.rejects_entire_batch(&[candidate]));
        for ordinal in [4, 5, 6] {
            cache.submit_request(child_page_keys(parent.key)[ordinal]);
        }
        assert_eq!(cache.take_generation_jobs(1).len(), 1);
        let snapshot = |cache: &ResidencyCache| {
            (
                cache
                    .resident
                    .iter()
                    .map(|(key, page)| {
                        (
                            *key,
                            page.description,
                            page.resident_slot,
                            page.parent_slot,
                            page.last_touched,
                        )
                    })
                    .collect::<Vec<_>>(),
                cache.payload_moves.clone(),
                (cache.next_slot, cache.free_slots.clone()),
                (
                    cache.requests.clone(),
                    cache.ordered_requests.clone(),
                    cache.next_request,
                ),
                (cache.retired_touches.clone(), cache.worst_leaf),
                (
                    cache.focus.voxel_x.to_bits(),
                    cache.focus.voxel_z.to_bits(),
                    cache.frame,
                    cache.table_revision,
                ),
            )
        };
        let previous = snapshot(&cache);
        let offsets: Vec<_> = cache
            .resident
            .keys()
            .map(|key| (*key, cache.payload_word_offset(*key)))
            .collect();
        let pending = cache.pending_payload_build_count();
        let grown_config = ResidencyConfig {
            resident_page_capacity: 25,
            payload_slab_capacity: 5,
            request_capacity: 40,
        };
        assert!(cache.grow(grown_config));
        assert_eq!(snapshot(&cache), previous);
        assert_eq!(cache.capacity(), 25);
        assert_eq!(cache.pool_byte_budget(), 5 * PAGE_BYTES);
        assert_eq!(cache.config.request_capacity, 40);
        assert_eq!(cache.pending_payload_build_count(), pending);
        assert!(cache.grow(grown_config));
        assert_eq!(snapshot(&cache), previous);
        assert_canonical_table_links(&cache);
        let hole = *cache.free_slots.first().unwrap();
        let newcomers = [
            describe(
                PageKey {
                    lod: 0,
                    x: -1,
                    y: 0,
                    z: 0,
                },
                ParentLink::default(),
            ),
            ResidentPageDescription {
                payload: PagePayload::ColumnMasks,
                ..describe(
                    PageKey {
                        lod: 0,
                        x: 200,
                        y: 0,
                        z: 0,
                    },
                    ParentLink::default(),
                )
            },
        ];
        assert_eq!(cache.admit(&newcomers), newcomers.map(|page| page.key));
        assert_eq!(cache.resident_slot(newcomers[0].key), Some(hole));
        for (key, offset) in offsets {
            assert_eq!(cache.payload_word_offset(key), offset);
        }
        assert_eq!(cache.payload_moves, previous.1);
        assert_canonical_table_links(&cache);
        assert!(cache.page_table_is_revision_consistent());
    }

    #[test]
    fn growth_rejects_invalid_configurations_before_mutating_cache() {
        let config = ResidencyConfig {
            resident_page_capacity: 5,
            payload_slab_capacity: 1,
            request_capacity: 8,
        };
        let mut cache = ResidencyCache::new(config);
        let page = ResidentPageDescription {
            key: PageKey {
                lod: 0,
                x: 0,
                y: 0,
                z: 0,
            },
            payload: PagePayload::PackedColumns,
            revision: 7,
            child_revisions: [0; 8],
            parent: ParentLink::default(),
        };
        assert!(cache.publish(&[page]));
        cache.submit_request(PageKey { x: 1, ..page.key });
        let previous_payload = cache.payload.clone();
        let previous_revision = cache.table_revision();
        let previous_requests = cache.requests.clone();
        for rejected in [
            ResidencyConfig {
                resident_page_capacity: 4,
                ..config
            },
            ResidencyConfig {
                payload_slab_capacity: 0,
                ..config
            },
            ResidencyConfig {
                request_capacity: 7,
                ..config
            },
            ResidencyConfig {
                resident_page_capacity: 11,
                payload_slab_capacity: 2,
                ..config
            },
            ResidencyConfig {
                payload_slab_capacity: usize::MAX,
                ..config
            },
            ResidencyConfig {
                payload_slab_capacity: u32::MAX as usize / crate::gpu_data::layout::PAGE_WORD_COUNT
                    + 1,
                ..config
            },
        ] {
            assert!(!cache.grow(rejected));
            assert_eq!(cache.payload, previous_payload);
            assert_eq!(cache.table_revision(), previous_revision);
            assert_eq!(cache.requests, previous_requests);
            assert_eq!(cache.capacity(), config.resident_page_capacity);
            assert_eq!(cache.pool_byte_budget(), PAGE_BYTES);
            assert_eq!(cache.config.request_capacity, config.request_capacity);
            assert_eq!(cache.resident_slot(page.key), Some(0));
            assert_eq!(cache.revision(page.key), Some(7));
        }
    }

    #[test]
    fn replacement_payload_reconciliation_handles_duplicate_storage_and_slot_reuse() {
        let config = ResidencyConfig {
            resident_page_capacity: 10,
            payload_slab_capacity: 2,
            request_capacity: 10,
        };
        let mut cache = ResidencyCache::new(config);
        let packed: Vec<_> = (0..10)
            .map(|x| ResidentPageDescription {
                key: PageKey {
                    lod: 0,
                    x,
                    y: 0,
                    z: 0,
                },
                payload: PagePayload::PackedColumns,
                revision: 1,
                child_revisions: [0; 8],
                parent: ParentLink::default(),
            })
            .collect();
        assert!(cache.publish(&packed));
        let old = packed[0];
        let full = ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            revision: 2,
            ..old
        };
        // Earlier duplicates cannot release or change the final representation.
        assert!(cache.publish(&[full, old]));
        assert_eq!(cache.resident_count(), 10);
        assert_eq!(cache.revision(old.key), Some(1));
        assert!(cache.publish(&[old, full, full]));
        assert_eq!(cache.resident_count(), 6);
        assert_eq!(cache.revision(old.key), Some(2));

        assert!(cache.publish(&[old]));
        assert!(cache.publish(&packed));
        let newcomer = ResidentPageDescription {
            key: PageKey { x: -1, ..old.key },
            payload: PagePayload::ColumnMasks,
            ..old
        };
        let evicted_slot = cache.resident_slot(packed[5].key);
        assert!(cache.publish(&[newcomer, newcomer]));
        assert_eq!(cache.resident_count(), 6);
        assert_eq!(cache.resident_slot(newcomer.key), evicted_slot);
        assert_canonical_table_links(&cache);

        let mut cache = ResidencyCache::new(config);
        assert!(cache.publish(&packed));
        let changed_then_evicted = ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            ..packed[9]
        };
        let near = ResidentPageDescription {
            key: PageKey { x: -1, ..old.key },
            ..old
        };
        let never_allocated = ResidentPageDescription {
            key: PageKey { x: 1000, ..old.key },
            ..old
        };
        assert_eq!(
            cache.admit(&[changed_then_evicted, near, never_allocated]),
            vec![near.key]
        );
        assert_eq!(cache.resident_count(), 10);
        assert_eq!(cache.resident_slot(near.key), Some(9));
        assert!(!cache.contains(changed_then_evicted.key));
        assert!(!cache.contains(never_allocated.key));
        assert_canonical_table_links(&cache);
    }

    fn assert_canonical_table_links(cache: &ResidencyCache) {
        let table = cache.page_table();
        assert_eq!(table.len(), cache.resident.len());
        for (entry, (key, resident)) in table.iter().zip(&cache.resident) {
            assert_eq!(entry.key, *key);
            assert_eq!(entry.revision, resident.description.revision);
            assert_eq!(entry.resident_slot, resident.resident_slot);
            assert_eq!(
                entry.parent_slot,
                resident
                    .description
                    .parent
                    .parent
                    .map(|parent| cache.resident[&parent].resident_slot)
            );
            let mut expected_children = [None; 8];
            if key.lod > 0 {
                for child in child_page_keys(*key) {
                    if let Some(page) = cache.resident.get(&child)
                        && page.description.parent.parent == Some(*key)
                    {
                        expected_children[page.description.parent.child_ordinal as usize] =
                            Some(page.resident_slot);
                    }
                }
            }
            assert_eq!(entry.child_slots, expected_children);
        }
        if let Some(bound) = cache.worst_leaf {
            let actual = table
                .iter()
                .filter(|page| page.child_slots.iter().all(Option::is_none))
                .map(|page| &cache.resident[&page.key])
                .map(|page| cache.eviction_rank(&page.description, page.last_touched))
                .min()
                .expect("A cached leaf bound requires a resident leaf");
            assert!(
                bound <= actual,
                "Cached bound exceeds the actual leaf minimum"
            );
        }
    }

    #[test]
    fn table_links_preserve_sparse_high_slots_after_payload_eviction() {
        let mut cache = ResidencyCache::new(ResidencyConfig {
            resident_page_capacity: 10,
            payload_slab_capacity: 2,
            request_capacity: 10,
        });
        let describe = |key, parent| ResidentPageDescription {
            key,
            payload: PagePayload::PackedColumns,
            revision: 1,
            child_revisions: [1; 8],
            parent,
        };
        let fillers: Vec<_> = (0..8)
            .map(|x| {
                describe(
                    PageKey {
                        lod: 0,
                        x,
                        y: 0,
                        z: 0,
                    },
                    ParentLink::default(),
                )
            })
            .collect();
        assert!(cache.publish(&fillers));
        let parent = describe(
            PageKey {
                lod: 1,
                x: 100,
                y: 0,
                z: 0,
            },
            ParentLink::default(),
        );
        let child = describe(
            child_page_keys(parent.key)[0],
            ParentLink {
                parent: Some(parent.key),
                child_ordinal: 0,
            },
        );
        assert!(cache.publish(&[parent]));
        assert!(cache.publish(&[child]));
        assert_eq!(cache.resident_slot(parent.key), Some(8));
        assert_eq!(cache.resident_slot(child.key), Some(9));
        assert_canonical_table_links(&cache);

        let full = [parent, child].map(|page| ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            ..page
        });
        assert!(cache.publish(&full));
        assert_eq!(cache.resident_count(), 2);
        assert_eq!(cache.resident_slot(parent.key), Some(8));
        assert_eq!(cache.resident_slot(child.key), Some(9));
        assert_canonical_table_links(&cache);

        let newcomer = describe(
            PageKey {
                x: -1,
                ..fillers[0].key
            },
            ParentLink::default(),
        );
        assert!(cache.publish(&[newcomer]));
        assert!(!cache.contains(child.key));
        assert_eq!(cache.resident_slot(newcomer.key), Some(0));
        assert_canonical_table_links(&cache);
        assert!(cache.publish(&[child]));
        assert_eq!(cache.resident_slot(child.key), Some(1));
        assert_eq!(cache.resident_slot(parent.key), Some(8));
        assert_canonical_table_links(&cache);
    }

    #[test]
    fn table_links_follow_root_promotion_reattachment_and_reused_slots() {
        let mut cache = ResidencyCache::new(ResidencyConfig {
            resident_page_capacity: 3,
            payload_slab_capacity: 3,
            request_capacity: 3,
        });
        let root = PageKey {
            lod: 2,
            x: 0,
            y: 0,
            z: 0,
        };
        let child = child_page_keys(root)[0];
        let describe = |key, parent| ResidentPageDescription {
            key,
            payload: PagePayload::ColumnMasks,
            revision: 1,
            child_revisions: [1; 8],
            parent,
        };
        let root_page = describe(root, ParentLink::default());
        let linked_child = describe(
            child,
            ParentLink {
                parent: Some(root),
                child_ordinal: 0,
            },
        );
        let promoted_child = describe(child, ParentLink::default());
        assert!(cache.publish(&[linked_child, root_page]));
        assert_canonical_table_links(&cache);
        assert!(cache.publish(&[promoted_child]));
        assert_canonical_table_links(&cache);
        assert!(cache.publish(&[linked_child]));
        assert_canonical_table_links(&cache);

        let far = describe(
            PageKey {
                lod: 0,
                x: 1024,
                y: 0,
                z: 0,
            },
            ParentLink::default(),
        );
        assert!(cache.publish(&[far]));
        let reclaimed_slot = cache.resident_slot(far.key);
        let fine = child_page_keys(child)[0];
        let fine_page = describe(
            fine,
            ParentLink {
                parent: Some(child),
                child_ordinal: 0,
            },
        );
        assert!(cache.publish(&[fine_page]));
        assert!(!cache.contains(far.key));
        assert_eq!(cache.resident_slot(fine), reclaimed_slot);
        assert_canonical_table_links(&cache);

        let mut invalid_root = root_page;
        invalid_root.child_revisions[0] = 2;
        assert!(!cache.publish(&[invalid_root]));
        assert_canonical_table_links(&cache);
        let mut revised_child = linked_child;
        revised_child.revision = 2;
        assert!(cache.publish(&[revised_child, invalid_root]));
        assert_canonical_table_links(&cache);
    }

    #[test]
    fn touch_cleanup_preserves_same_frame_reinsertion_and_failed_transactions() {
        let mut cache = ResidencyCache::new(ResidencyConfig {
            resident_page_capacity: 1,
            payload_slab_capacity: 1,
            request_capacity: 1,
        });
        let page = |x| ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            key: PageKey {
                lod: 0,
                x,
                y: 0,
                z: 0,
            },
            revision: 1,
            child_revisions: [0; 8],
            parent: ParentLink::default(),
        };
        let (a, b) = (page(0), page(1));
        let age = |cache: &ResidencyCache| {
            cache
                .resident
                .get(&a.key)
                .map(|p| p.last_touched)
                .or_else(|| cache.retired_touches.get(&a.key).copied())
                .unwrap_or(0)
        };
        cache.begin_frame(ResidencyFocus::default());
        assert!(cache.publish(&[a]));
        cache.touch(a.key);
        assert!(cache.publish(&[b]));
        assert!(cache.publish(&[a]));
        cache.begin_frame(ResidencyFocus::default());
        assert_eq!(age(&cache), 1);

        let mut invalid = b;
        invalid.parent.parent = Some(b.key.parent());
        assert!(!cache.publish(&[invalid]));
        cache.begin_frame(ResidencyFocus::default());
        assert_eq!(age(&cache), 1);

        assert!(cache.publish(&[b]));
        cache.begin_frame(ResidencyFocus::default());
        assert_eq!(age(&cache), 0);
        assert!(cache.publish(&[a]));
        assert_eq!(age(&cache), 0);
        cache.touch(a.key);
        cache.begin_frame(ResidencyFocus::default());
        assert_eq!(age(&cache), 4);
    }

    #[test]
    fn insertion_matches_replacement_transactions_and_preserves_dense_slots() {
        let config = ResidencyConfig {
            resident_page_capacity: 64,
            payload_slab_capacity: 64,
            request_capacity: 64,
        };
        let (mut incremental, mut reference) =
            (ResidencyCache::new(config), ResidencyCache::new(config));
        let root = PageKey {
            lod: 2,
            x: -1,
            y: 0,
            z: -1,
        };
        let describe = |key, parent| ResidentPageDescription {
            key,
            payload: PagePayload::ColumnMasks,
            revision: 1,
            child_revisions: [1; 8],
            parent,
        };
        let parent = describe(root, ParentLink::default());
        let children = child_page_keys(root).map(|key| {
            describe(
                key,
                ParentLink {
                    parent: Some(root),
                    child_ordinal: key.child_ordinal() as u8,
                },
            )
        });
        let mut invalid = children[1];
        invalid.revision = 2;
        let mut wrong_ordinal = children[1];
        wrong_ordinal.parent.child_ordinal = 7;
        let mut batches = vec![
            vec![children[0]], // Absent parent: roll back every insertion.
            vec![parent, children[0], invalid],
            vec![children[0], parent, parent], // Duplicates and child before parent.
            vec![children[1], wrong_ordinal],  // Last duplicate wins, then fails validation.
            vec![wrong_ordinal, children[1]],
            children[2..].to_vec(),
        ];
        for child in children {
            batches.push(
                child_page_keys(child.key)
                    .map(|key| {
                        describe(
                            key,
                            ParentLink {
                                parent: Some(child.key),
                                child_ordinal: key.child_ordinal() as u8,
                            },
                        )
                    })
                    .to_vec(),
            );
        }
        for (step, batch) in batches.iter().enumerate() {
            let require_all = step % 2 == 0;
            assert_eq!(
                incremental.update(batch, require_all),
                reference.replace_pages(batch, require_all),
                "transaction {step}"
            );
            let snapshot = |cache: &ResidencyCache| {
                cache
                    .resident
                    .iter()
                    .map(|(key, page)| (*key, page.description, page.resident_slot))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                snapshot(&incremental),
                snapshot(&reference),
                "transaction {step}"
            );
            let slots: BTreeSet<_> = incremental
                .resident
                .values()
                .map(|p| p.resident_slot)
                .collect();
            assert_eq!(slots, (0..incremental.resident_count()).collect());
            assert!(incremental.page_table_is_revision_consistent());
            assert_canonical_table_links(&incremental);
            assert_canonical_table_links(&reference);
        }
        assert_eq!(incremental.resident_count(), config.resident_page_capacity);
    }

    #[test]
    fn rejection_bound_survives_touches_and_unchanged_focus() {
        let mut cache = ResidencyCache::new(ResidencyConfig {
            resident_page_capacity: 3,
            payload_slab_capacity: 3,
            request_capacity: 3,
        });
        let describe = |key, parent| ResidentPageDescription {
            key,
            payload: PagePayload::ColumnMasks,
            revision: 1,
            child_revisions: [1; 8],
            parent,
        };
        let near = PageKey {
            lod: 1,
            x: 0,
            y: 0,
            z: 0,
        };
        let far = PageKey { x: 100, ..near };
        let near_child = child_page_keys(near)[0];
        let far_child = child_page_keys(far)[0];
        assert!(cache.publish(&[
            describe(near, ParentLink::default()),
            describe(far, ParentLink::default()),
            describe(
                near_child,
                ParentLink {
                    parent: Some(near),
                    child_ordinal: 0,
                },
            ),
        ]));
        let candidate = describe(
            far_child,
            ParentLink {
                parent: Some(far),
                child_ordinal: 0,
            },
        );
        cache.begin_frame(ResidencyFocus::default());
        assert!(cache.rejects_entire_batch(&[candidate]));
        let bound = cache.worst_leaf.expect("Rejection caches the leaf bound");
        assert_eq!(bound.key, near_child);

        // Touching the old minimum raises its rank. The stored lower bound
        // must still avoid another full hierarchy scan.
        cache.touch(near_child);
        assert_eq!(cache.worst_leaf, Some(bound));
        let touched = &cache.resident[&near_child];
        assert!(cache.eviction_rank(&touched.description, touched.last_touched) > bound);
        cache.touch(far);
        assert_eq!(cache.worst_leaf, Some(bound));
        cache.begin_frame(ResidencyFocus::default());
        assert_eq!(cache.worst_leaf, Some(bound));
        assert!(cache.admit(&[candidate]).is_empty());
        assert_eq!(cache.worst_leaf, Some(bound));

        cache.begin_frame(ResidencyFocus {
            voxel_x: page_bounds(far).minimum.x as f64,
            voxel_z: 0.0,
        });
        assert!(cache.worst_leaf.is_none());
        assert_eq!(cache.admit(&[candidate]), vec![far_child]);
        let final_bound = cache.eviction_rank(&candidate, 0);
        assert_eq!(
            cache.worst_leaf,
            Some(final_bound),
            "Admission retains the final hierarchy's least-ranked leaf"
        );
        assert!(!cache.contains(near_child));
        assert_canonical_table_links(&cache);

        let mut invalid = candidate;
        invalid.parent.child_ordinal = 7;
        assert!(cache.admit(&[candidate, invalid]).is_empty());
        assert_eq!(cache.worst_leaf, Some(final_bound));

        // Protected incoming leaves were excluded from the eviction index.
        // Its first entry therefore cannot bound the committed hierarchy.
        let protected = describe(PageKey { x: -1000, ..near }, ParentLink::default());
        assert!(cache.publish(&[protected]));
        assert!(cache.worst_leaf.is_none());
        let replacement = describe(PageKey { x: -500, ..near }, ParentLink::default());
        assert_eq!(cache.admit(&[replacement]), vec![replacement.key]);
        assert!(!cache.contains(protected.key));
        assert_canonical_table_links(&cache);
    }

    #[test]
    fn admission_bound_matches_full_transactions() {
        for mixed in [false, true] {
            for shared in [false, true] {
                admission_bound_case(mixed, shared);
            }
        }
    }

    fn admission_bound_case(mixed: bool, shared: bool) {
        let mut catalogue = vec![ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            key: PageKey {
                lod: 3,
                x: 0,
                y: 0,
                z: 0,
            },
            revision: 1,
            child_revisions: [1; 8],
            parent: ParentLink::default(),
        }];
        let mut index = 0;
        while index < catalogue.len() {
            let parent = catalogue[index].key;
            if parent.lod > 0 {
                for (i, key) in child_page_keys(parent).into_iter().enumerate() {
                    catalogue.push(ResidentPageDescription {
                        key,
                        payload: PagePayload::ColumnMasks,
                        revision: 1,
                        child_revisions: [1; 8],
                        parent: ParentLink {
                            parent: Some(parent),
                            child_ordinal: i as u8,
                        },
                    });
                }
            }
            index += 1;
        }
        if mixed {
            for (index, page) in catalogue.iter_mut().enumerate() {
                page.payload = if index % 8 == 0 {
                    PagePayload::ColumnMasks
                } else {
                    PagePayload::PackedColumns
                };
            }
        }
        if shared {
            for (index, page) in catalogue.iter_mut().enumerate() {
                if page.key.lod > 0 && index % 3 != 0 {
                    page.payload = PagePayload::ProceduralHeights { seed: 42 };
                }
            }
        }
        let config = ResidencyConfig {
            resident_page_capacity: 96,
            payload_slab_capacity: match (mixed, shared) {
                (true, true) => 36,
                (true, false) => 32,
                (false, _) => 96,
            },
            request_capacity: 96,
        };
        let (mut bounded, mut reference) =
            (ResidencyCache::new(config), ResidencyCache::new(config));
        for cache in [&mut bounded, &mut reference] {
            assert!(cache.publish(&catalogue[..96]));
        }
        let mut random = 0x4923a71u32;
        let mut keyed_touch_history = BTreeMap::new();
        let mut rejected = 0;
        for step in 0..2048 {
            let mut next = || {
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                random as usize
            };
            if step % 64 == 0 {
                let focus = ResidencyFocus {
                    voxel_x: (next() & 127) as f64,
                    voxel_z: (next() & 127) as f64,
                };
                bounded.begin_frame(focus);
                reference.begin_frame(focus);
                keyed_touch_history.retain(|key, _| bounded.contains(*key));
            }
            let touched = catalogue[next() % catalogue.len()].key;
            bounded.touch(touched);
            reference.touch(touched);
            if bounded.contains(touched) {
                keyed_touch_history.insert(touched, bounded.frame);
            }
            let pages: Vec<_> = (0..1 + next() % 8)
                .map(|_| {
                    let mut d = catalogue[next() % catalogue.len()];
                    if next() & 31 == 0 {
                        d.revision = 2;
                    }
                    if mixed {
                        d.payload = if next() & 3 == 0 {
                            PagePayload::ColumnMasks
                        } else {
                            PagePayload::PackedColumns
                        };
                    }
                    if shared && d.key.lod > 0 && next() & 3 != 0 {
                        d.payload = PagePayload::ProceduralHeights { seed: 42 };
                    }
                    d
                })
                .collect();
            if step % 5 == 0 {
                assert_eq!(bounded.publish(&pages), reference.publish(&pages));
            } else {
                rejected += usize::from(bounded.rejects_entire_batch(&pages));
                let expected: Vec<_> = if reference.update(&pages, false) {
                    pages
                        .iter()
                        .filter(|d| reference.contains(d.key))
                        .map(|d| d.key)
                        .collect()
                } else {
                    Vec::new()
                };
                assert_eq!(bounded.admit(&pages), expected);
            }
            let snapshot = |c: &ResidencyCache| {
                c.resident
                    .iter()
                    .map(|(key, p)| (*key, p.description, p.resident_slot))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                snapshot(&bounded),
                snapshot(&reference),
                "transaction {step}"
            );
            assert_canonical_table_links(&bounded);
            assert_canonical_table_links(&reference);
            assert_eq!(
                bounded.payload, reference.payload,
                "payload at transaction {step}"
            );
            assert_eq!(
                bounded.payload_moves, reference.payload_moves,
                "moves at transaction {step}"
            );
            assert_eq!(
                bounded.free_slots, reference.free_slots,
                "metadata holes at transaction {step}"
            );
            assert_eq!(
                bounded.payload.used_units(),
                full_pool_payload_units(&bounded.resident)
            );
            for (key, page) in &bounded.resident {
                assert_eq!(
                    page.last_touched,
                    keyed_touch_history.get(key).copied().unwrap_or(0),
                    "Timestamp changed at transaction {step}, key {key:?}"
                );
            }
            for (key, touched) in &keyed_touch_history {
                if !bounded.contains(*key) {
                    assert_eq!(
                        bounded.retired_touches.get(key),
                        Some(touched),
                        "Evicted timestamp changed at transaction {step}, key {key:?}"
                    );
                }
            }
        }
        assert!(
            rejected > 0,
            "Exercise the bound, not only the full transaction path"
        );
    }
}
