use crate::{
    fast_hash::{FastBuildHasher, FastHashMap, FastHashSet},
    gpu_data::{PAGE_BYTES, layout::PACKED_PAGES_PER_SLAB},
    voxel_hierarchy::{MAXIMUM_LOD, PageKey, child_page_keys, page_bounds},
};
pub mod payload;
mod payload_store;
pub use payload::{PageStorage, PayloadMove, PayloadWordOffset};
use payload_store::PayloadStore;
pub use payload_store::{PagePayload, PayloadBuild};
use std::{
    cmp::{Ordering, Reverse},
    collections::{BTreeMap, BTreeSet, BinaryHeap},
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
    child_slots: [Option<usize>; 8],
    child_count: u8,
    last_touched: u64,
}
#[derive(Clone, Copy, Debug)]
struct RankedRequest {
    distance: f64,
    key: PageKey,
}
impl PartialEq for RankedRequest {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for RankedRequest {}
impl PartialOrd for RankedRequest {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for RankedRequest {
    fn cmp(&self, other: &Self) -> Ordering {
        self.distance
            .total_cmp(&other.distance)
            .then_with(|| self.key.cmp(&other.key))
    }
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
    slots: Vec<Option<ResidentPage>>,
    slot_by_key: FastHashMap<PageKey, usize>,
    ordered_keys: BTreeMap<PageKey, usize>,
    payload: PayloadStore,
    payload_moves: Vec<Vec<PayloadMove>>,
    next_slot: usize,
    free_slots: BTreeSet<usize>,
    requests: FastHashSet<PageKey>,
    request_heap: BinaryHeap<RankedRequest>,
    ordered_requests: Vec<PageKey>,
    next_request: usize,
    retired_touches: FastHashMap<PageKey, u64>,
    // Touches may raise the true minimum, leaving this conservative bound valid.
    worst_leaf: Option<EvictionRank>,
    // Lazy min-heap of evictable leaves for the current focus; invalidated only on focus change.
    leaf_heap: Option<BinaryHeap<Reverse<EvictionRank>>>,
    dirty_slots: Vec<usize>,
    dirty_overflow: bool,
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
            slots: Vec::new(),
            slot_by_key: FastHashMap::with_hasher(FastBuildHasher),
            ordered_keys: BTreeMap::new(),
            payload: PayloadStore::new(config.payload_slab_capacity),
            payload_moves: Vec::new(),
            next_slot: 0,
            free_slots: BTreeSet::new(),
            requests: FastHashSet::with_hasher(FastBuildHasher),
            request_heap: BinaryHeap::new(),
            ordered_requests: Vec::new(),
            next_request: 0,
            retired_touches: FastHashMap::with_hasher(FastBuildHasher),
            worst_leaf: None,
            leaf_heap: None,
            dirty_slots: Vec::new(),
            dirty_overflow: true,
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
        self.slot_by_key.len()
    }
    pub fn request_count(&self) -> usize {
        self.requests.len()
    }
    pub fn table_revision(&self) -> u64 {
        self.table_revision
    }
    pub fn contains(&self, key: PageKey) -> bool {
        self.slot_by_key.contains_key(&key)
    }
    pub fn resident_slot(&self, key: PageKey) -> Option<usize> {
        self.slot_by_key.get(&key).copied()
    }
    pub fn payload_word_offset(&self, key: PageKey) -> Option<PayloadWordOffset> {
        self.payload.offset(self.resident_slot(key)?)
    }
    pub fn revision(&self, key: PageKey) -> Option<u64> {
        let slot = self.resident_slot(key)?;
        self.slots[slot].as_ref().map(|page| page.description.revision)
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
            self.leaf_heap = None;
        }
        self.focus = focus;
        self.requests.clear();
        self.request_heap.clear();
        self.ordered_requests.clear();
        self.next_request = 0;
        self.frame += 1;
        // Reinserted pages already own their timestamp. Only the same frame
        // may reuse the age of an evicted page.
        self.retired_touches.clear();
    }
    /// Time complexity: O(1) expected.
    pub fn touch(&mut self, key: PageKey) {
        if let Some(&slot) = self.slot_by_key.get(&key)
            && let Some(page) = self.slots[slot].as_mut()
        {
            page.last_touched = self.frame;
            // Touches only raise eviction ranks. The cached leaf rank remains
            // a lower bound until the focus or resident hierarchy changes.
        }
    }
    pub(crate) fn slot_count(&self) -> usize {
        self.slots.len()
    }
    pub(crate) fn slot_entry(&self, slot: usize) -> Option<PageTableEntry> {
        let p = self.slots.get(slot)?.as_ref()?;
        Some(PageTableEntry {
            key: p.description.key,
            revision: p.description.revision,
            resident_slot: p.resident_slot,
            payload_word_offset: self
                .payload
                .offset(p.resident_slot)
                .expect("Resident pages own payload storage"),
            parent_slot: p.parent_slot,
            child_slots: p.child_slots,
        })
    }
    pub(crate) fn take_dirty_slots(&mut self) -> Option<Vec<usize>> {
        if self.dirty_overflow {
            self.dirty_overflow = false;
            self.dirty_slots.clear();
            None
        } else {
            Some(std::mem::take(&mut self.dirty_slots))
        }
    }
    fn record_dirty_slot(&mut self, slot: usize) {
        if !self.dirty_overflow {
            if self.dirty_slots.len() >= 4096 {
                self.dirty_overflow = true;
                self.dirty_slots.clear();
            } else {
                self.dirty_slots.push(slot);
            }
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
    /// Time complexity: O(log Q) amortized for `Q = request_capacity`.
    pub fn submit_request(&mut self, key: PageKey) {
        if self.requests.contains(&key) {
            return;
        }
        self.ordered_requests.clear();
        self.next_request = 0;
        let entry = RankedRequest {
            distance: self.distance(key),
            key,
        };
        if self.requests.len() < self.config.request_capacity {
            self.requests.insert(key);
            self.request_heap.push(entry);
            return;
        }
        while let Some(&worst) = self.request_heap.peek() {
            if !self.requests.contains(&worst.key) {
                self.request_heap.pop();
                continue;
            }
            if entry < worst {
                self.request_heap.pop();
                self.requests.remove(&worst.key);
                self.requests.insert(key);
                self.request_heap.push(entry);
            }
            break;
        }
    }
    /// Time complexity: O(Q log Q) on first drain after new submissions, O(K) per slice.
    pub fn take_generation_jobs(&mut self, maximum: usize) -> Vec<PageKey> {
        if self.ordered_requests.is_empty() && !self.requests.is_empty() {
            let mut ranked: Vec<_> = self
                .requests
                .iter()
                .map(|&k| RankedRequest {
                    distance: self.distance(k),
                    key: k,
                })
                .collect();
            ranked.sort_unstable();
            self.ordered_requests = ranked.into_iter().map(|r| r.key).collect();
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
    fn resident_get(&self, key: &PageKey) -> Option<&ResidentPage> {
        let &slot = self.slot_by_key.get(key)?;
        self.slots[slot].as_ref()
    }
    fn link_valid_lookup<'a>(
        d: &ResidentPageDescription,
        mut lookup: impl FnMut(PageKey) -> Option<&'a ResidentPageDescription>,
    ) -> bool {
        let Some(parent) = d.parent.parent else {
            return true;
        };
        let Some(p) = lookup(parent) else {
            return false;
        };
        let ordinal = d.parent.child_ordinal as usize;
        parent.lod > 0
            && ordinal < 8
            && child_page_keys(parent)[ordinal] == d.key
            && p.child_revisions[ordinal] == d.revision
    }
    pub fn page_table_is_revision_consistent(&self) -> bool {
        self.slots.iter().flatten().all(|p| {
            Self::link_valid_lookup(&p.description, |k| {
                self.resident_get(&k).map(|parent| &parent.description)
            })
        })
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
    /// Time complexity: O(B) when cached, O(N) on first check after focus/hierarchy change.
    fn rejects_entire_batch(&mut self, pages: &[ResidentPageDescription]) -> bool {
        if (self.resident_count() != self.capacity()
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
                let rank = self
                    .slots
                    .iter()
                    .flatten()
                    .filter(|p| p.child_count == 0)
                    .map(|p| self.eviction_rank(&p.description, p.last_touched))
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
            self.resident_get(&d.key)
                .is_some_and(|p| p.description == *d)
        }) {
            return true;
        }
        if pages.len() <= self.capacity() - self.resident_count()
            && pages.iter().all(|d| !self.contains(d.key))
            && self.payload.additional_units(pages) <= self.payload.free_units()
        {
            return self.insert_new_pages(pages);
        }
        self.replace_pages(pages, require_all)
    }
    /// Time complexity: O(B log N) for `B = pages.len()` and `N = resident_count`.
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
        // Validate links against existing pages plus this batch before mutating state.
        let valid = additions.values().all(|d| {
            Self::link_valid_lookup(d, |parent| {
                additions
                    .get(&parent)
                    .or_else(|| self.resident_get(&parent).map(|p| &p.description))
            })
        });
        if !valid {
            return false;
        }
        let owners: Vec<_> = additions
            .values()
            .zip(&slots)
            .map(|(description, slot)| (*slot, *description))
            .collect();
        let Some(moves) = self.payload.insert(&owners) else {
            return false;
        };
        for &slot in &slots {
            self.free_slots.remove(&slot);
            self.next_slot = self.next_slot.max(slot + 1);
        }
        if self.slots.len() < self.next_slot {
            self.slots.resize_with(self.next_slot, || None);
        }
        for ((&key, &description), &slot) in additions.iter().zip(&slots) {
            let last_touched = self.retired_touches.get(&key).copied().unwrap_or(0);
            self.slots[slot] = Some(ResidentPage {
                description,
                resident_slot: slot,
                parent_slot: None,
                child_slots: [None; 8],
                child_count: 0,
                last_touched,
            });
            self.slot_by_key.insert(key, slot);
            self.ordered_keys.insert(key, slot);
        }
        for &slot in &slots {
            let parent_link = self.slots[slot].as_ref().unwrap().description.parent;
            if let Some(parent_key) = parent_link.parent {
                let parent_slot = self.slot_by_key[&parent_key];
                self.slots[slot].as_mut().unwrap().parent_slot = Some(parent_slot);
                let parent = self.slots[parent_slot].as_mut().unwrap();
                let ord = parent_link.child_ordinal as usize;
                if parent.child_slots[ord].replace(slot).is_none() {
                    parent.child_count += 1;
                }
            }
        }
        if let Some(heap) = &mut self.leaf_heap {
            let focus = self.focus;
            for &slot in &slots {
                let page = self.slots[slot].as_ref().unwrap();
                if page.child_count == 0 {
                    let b = page_bounds(page.description.key);
                    let x = focus.voxel_x
                        - focus.voxel_x.clamp(b.minimum.x as f64, b.maximum.x as f64);
                    let z = focus.voxel_z
                        - focus.voxel_z.clamp(b.minimum.z as f64, b.maximum.z as f64);
                    heap.push(Reverse(EvictionRank {
                        key: page.description.key,
                        root: page.description.parent.parent.is_none(),
                        distance: x * x + z * z,
                        last_touched: page.last_touched,
                    }));
                }
            }
        }
        if !moves.is_empty() {
            self.dirty_overflow = true;
            self.dirty_slots.clear();
            self.payload_moves.push(moves);
        } else {
            for &slot in &slots {
                self.record_dirty_slot(slot);
                if let Some(parent_slot) = self.slots[slot].as_ref().unwrap().parent_slot {
                    self.record_dirty_slot(parent_slot);
                }
            }
        }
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
    /// Atomic, zero-clone replacement transaction.
    /// Time complexity: O((B + E) log N) amortized after the lazy leaf heap is built once per focus
    /// (O(N) on first eviction at a new focus), where `B = pages.len()`, `E = evicted count`,
    /// `N = resident_count`.
    fn replace_pages(&mut self, pages: &[ResidentPageDescription], require_all: bool) -> bool {
        #[cfg(test)]
        let audit_full_pool = self.capacity() <= 4096;

        // Collapse duplicate inputs with last-wins semantics in canonical key order.
        let mut incoming: BTreeMap<PageKey, ResidentPageDescription> = BTreeMap::new();
        for &d in pages {
            incoming.insert(d.key, d);
        }
        let protected: FastHashSet<PageKey> = if require_all {
            incoming.keys().copied().collect()
        } else {
            FastHashSet::with_hasher(FastBuildHasher)
        };

        let mut updated_existing: FastHashMap<PageKey, (usize, ResidentPageDescription)> =
            FastHashMap::with_hasher(FastBuildHasher);
        let mut pending_new: FastHashMap<PageKey, (ResidentPageDescription, u64)> =
            FastHashMap::with_hasher(FastBuildHasher);
        let mut payload_budget = self.payload.budget();
        let mut child_count_overrides: FastHashMap<PageKey, usize> =
            FastHashMap::with_hasher(FastBuildHasher);

        let base_child_count = |cache: &ResidencyCache, key: PageKey| -> usize {
            cache
                .resident_get(&key)
                .map_or(0, |page| page.child_count as usize)
        };
        let adjust_child_count = |key: PageKey, delta: isize, overrides: &mut FastHashMap<PageKey, usize>, cache: &ResidencyCache| {
            let entry = overrides
                .entry(key)
                .or_insert_with(|| base_child_count(cache, key));
            *entry = (*entry as isize + delta) as usize;
        };

        let mut reparented_old_parents = Vec::new();
        for (&key, &desc) in &incoming {
            if let Some(&slot) = self.slot_by_key.get(&key) {
                let previous = self.slots[slot].as_ref().unwrap().description;
                payload_budget.remove(previous);
                payload_budget.add(desc);
                updated_existing.insert(key, (slot, desc));
                if previous.parent.parent != desc.parent.parent {
                    if let Some(old_parent) = previous.parent.parent {
                        adjust_child_count(old_parent, -1, &mut child_count_overrides, self);
                        reparented_old_parents.push(old_parent);
                    }
                    if let Some(new_parent) = desc.parent.parent {
                        adjust_child_count(new_parent, 1, &mut child_count_overrides, self);
                    }
                }
            } else {
                let touched = self.retired_touches.get(&key).copied().unwrap_or(0);
                payload_budget.add(desc);
                pending_new.insert(key, (desc, touched));
                if let Some(new_parent) = desc.parent.parent {
                    adjust_child_count(new_parent, 1, &mut child_count_overrides, self);
                }
            }
        }

        let mut effective_count = self.resident_count() + pending_new.len();
        let maximum_units = self.config.payload_slab_capacity * PACKED_PAGES_PER_SLAB;
        let mut evicted_keys: FastHashSet<PageKey> = FastHashSet::with_hasher(FastBuildHasher);
        let mut evicted_existing: Vec<(PageKey, usize, u64)> = Vec::new();
        let mut restore_heap: Vec<EvictionRank> = Vec::new();
        let mut leaf_bound = None;

        #[cfg(test)]
        if audit_full_pool {
            let proposed = tests::build_proposed_map(
                &self.slots,
                &self.ordered_keys,
                self.config.resident_page_capacity,
                &updated_existing,
                &pending_new,
                &evicted_keys,
            );
            assert_eq!(
                payload_budget.used_units(),
                tests::full_pool_payload_units(&proposed),
                "Incremental payload budget differs from the full-pool census"
            );
        }

        if effective_count > self.config.resident_page_capacity
            || payload_budget.used_units() > maximum_units
        {
            let focus = self.focus;
            let rank_of = |description: &ResidentPageDescription, last_touched: u64| {
                let key = description.key;
                let b = page_bounds(key);
                let x = focus.voxel_x
                    - focus.voxel_x.clamp(b.minimum.x as f64, b.maximum.x as f64);
                let z = focus.voxel_z
                    - focus.voxel_z.clamp(b.minimum.z as f64, b.maximum.z as f64);
                EvictionRank {
                    key,
                    root: description.parent.parent.is_none(),
                    distance: x * x + z * z,
                    last_touched,
                }
            };
            let leaf_heap = self.leaf_heap.get_or_insert_with(|| {
                let leaves: Vec<_> = self
                    .slots
                    .iter()
                    .flatten()
                    .filter(|p| p.child_count == 0)
                    .map(|p| Reverse(rank_of(&p.description, p.last_touched)))
                    .collect();
                BinaryHeap::from(leaves)
            });
            let slots = &self.slots;
            let slot_by_key = &self.slot_by_key;
            let base_child_count_ref = |key: PageKey| -> usize {
                slot_by_key
                    .get(&key)
                    .and_then(|&slot| slots[slot].as_ref())
                    .map_or(0, |page| page.child_count as usize)
            };
            let mut local_leaves: BinaryHeap<Reverse<EvictionRank>> = BinaryHeap::new();
            for (&key, &desc) in &incoming {
                let count = child_count_overrides
                    .get(&key)
                    .copied()
                    .unwrap_or_else(|| base_child_count_ref(key));
                if count == 0 && !protected.contains(&key) {
                    let touched = if let Some(&(slot, _)) = updated_existing.get(&key) {
                        slots[slot].as_ref().unwrap().last_touched
                    } else {
                        pending_new[&key].1
                    };
                    local_leaves.push(Reverse(rank_of(&desc, touched)));
                }
            }
            for old_parent in reparented_old_parents {
                if !incoming.contains_key(&old_parent)
                    && !protected.contains(&old_parent)
                    && child_count_overrides.get(&old_parent).copied() == Some(0)
                    && let Some(&slot) = slot_by_key.get(&old_parent)
                    && let Some(page) = slots[slot].as_ref()
                {
                    local_leaves.push(Reverse(rank_of(&page.description, page.last_touched)));
                }
            }

            let effective_child_count =
                |overrides: &FastHashMap<PageKey, usize>, key: PageKey| -> usize {
                    overrides
                        .get(&key)
                        .copied()
                        .unwrap_or_else(|| base_child_count_ref(key))
                };

            let peek_heap = |heap: &mut BinaryHeap<Reverse<EvictionRank>>,
                             restore: &mut Vec<EvictionRank>,
                             evicted: &FastHashSet<PageKey>,
                             updated: &FastHashMap<PageKey, (usize, ResidentPageDescription)>,
                             overrides: &FastHashMap<PageKey, usize>,
                             protected: &FastHashSet<PageKey>|
             -> Option<EvictionRank> {
                loop {
                    let cand = heap.peek()?.0;
                    let Some(&slot) = slot_by_key.get(&cand.key) else {
                        heap.pop();
                        continue;
                    };
                    let base = slots[slot].as_ref().unwrap();
                    if base.child_count > 0 {
                        heap.pop();
                        continue;
                    }
                    if base.last_touched != cand.last_touched
                        || base.description.parent.parent.is_none() != cand.root
                    {
                        heap.pop();
                        heap.push(Reverse(rank_of(&base.description, base.last_touched)));
                        continue;
                    }
                    if evicted.contains(&cand.key)
                        || updated.contains_key(&cand.key)
                        || protected.contains(&cand.key)
                        || effective_child_count(overrides, cand.key) > 0
                    {
                        heap.pop();
                        restore.push(cand);
                        continue;
                    }
                    return Some(cand);
                }
            };

            let peek_local = |local: &mut BinaryHeap<Reverse<EvictionRank>>,
                              evicted: &FastHashSet<PageKey>,
                              overrides: &FastHashMap<PageKey, usize>,
                              protected: &FastHashSet<PageKey>|
             -> Option<EvictionRank> {
                loop {
                    let cand = local.peek()?.0;
                    if evicted.contains(&cand.key)
                        || protected.contains(&cand.key)
                        || effective_child_count(overrides, cand.key) > 0
                    {
                        local.pop();
                        continue;
                    }
                    return Some(cand);
                }
            };

            while effective_count > self.config.resident_page_capacity
                || payload_budget.used_units() > maximum_units
            {
                let heap_top = peek_heap(
                    leaf_heap,
                    &mut restore_heap,
                    &evicted_keys,
                    &updated_existing,
                    &child_count_overrides,
                    &protected,
                );
                let local_top = peek_local(
                    &mut local_leaves,
                    &evicted_keys,
                    &child_count_overrides,
                    &protected,
                );
                let eviction = match (heap_top, local_top) {
                    (Some(h), Some(l)) => {
                        if h <= l {
                            leaf_heap.pop();
                            restore_heap.push(h);
                            h
                        } else {
                            local_leaves.pop();
                            l
                        }
                    }
                    (Some(h), None) => {
                        leaf_heap.pop();
                        restore_heap.push(h);
                        h
                    }
                    (None, Some(l)) => {
                        local_leaves.pop();
                        l
                    }
                    (None, None) => {
                        for rank in restore_heap {
                            leaf_heap.push(Reverse(rank));
                        }
                        return false;
                    }
                };
                evicted_keys.insert(eviction.key);
                effective_count -= 1;

                let removed_desc = if let Some(&(slot, desc)) = updated_existing.get(&eviction.key)
                {
                    let touched = slots[slot].as_ref().unwrap().last_touched;
                    evicted_existing.push((eviction.key, slot, touched));
                    desc
                } else if let Some(&(desc, _)) = pending_new.get(&eviction.key) {
                    desc
                } else {
                    let slot = slot_by_key[&eviction.key];
                    let base = slots[slot].as_ref().unwrap();
                    evicted_existing.push((eviction.key, slot, base.last_touched));
                    base.description
                };
                payload_budget.remove(removed_desc);
                #[cfg(test)]
                if audit_full_pool {
                    let proposed = tests::build_proposed_map(
                        slots,
                        &self.ordered_keys,
                        self.config.resident_page_capacity,
                        &updated_existing,
                        &pending_new,
                        &evicted_keys,
                    );
                    assert_eq!(
                        payload_budget.used_units(),
                        tests::full_pool_payload_units(&proposed),
                        "Eviction payload budget differs from the full-pool census"
                    );
                }
                if let Some(parent_key) = removed_desc.parent.parent
                    && !evicted_keys.contains(&parent_key)
                {
                    let parent_exists = pending_new.contains_key(&parent_key)
                        || slot_by_key.contains_key(&parent_key);
                    if parent_exists {
                        let current = effective_child_count(&child_count_overrides, parent_key);
                        let next = current - 1;
                        child_count_overrides.insert(parent_key, next);
                        if next == 0 && !protected.contains(&parent_key) {
                            let (p_desc, p_touched) =
                                if let Some(&(slot, desc)) = updated_existing.get(&parent_key) {
                                    (desc, slots[slot].as_ref().unwrap().last_touched)
                                } else if let Some(&(desc, touched)) = pending_new.get(&parent_key)
                                {
                                    (desc, touched)
                                } else {
                                    let base = slots[slot_by_key[&parent_key]].as_ref().unwrap();
                                    (base.description, base.last_touched)
                                };
                            local_leaves.push(Reverse(rank_of(&p_desc, p_touched)));
                        }
                    }
                }
            }
            if !require_all {
                let heap_top = peek_heap(
                    leaf_heap,
                    &mut restore_heap,
                    &evicted_keys,
                    &updated_existing,
                    &child_count_overrides,
                    &protected,
                );
                let local_top = peek_local(
                    &mut local_leaves,
                    &evicted_keys,
                    &child_count_overrides,
                    &protected,
                );
                leaf_bound = match (heap_top, local_top) {
                    (Some(h), Some(l)) => Some(h.min(l)),
                    (Some(h), None) => Some(h),
                    (None, Some(l)) => Some(l),
                    (None, None) => None,
                };
            }
        }
        drop(payload_budget);

        let restore_on_fail = |cache: &mut ResidencyCache, restore: Vec<EvictionRank>| {
            if let Some(heap) = &mut cache.leaf_heap {
                for rank in restore {
                    heap.push(Reverse(rank));
                }
            }
        };

        let effective_desc = |key: PageKey| -> Option<&ResidentPageDescription> {
            if evicted_keys.contains(&key) {
                return None;
            }
            if let Some((desc, _)) = pending_new.get(&key) {
                return Some(desc);
            }
            if let Some((_, desc)) = updated_existing.get(&key) {
                return Some(desc);
            }
            self.resident_get(&key).map(|page| &page.description)
        };

        for &key in incoming.keys() {
            let Some(changed) = effective_desc(key) else {
                continue;
            };
            if !Self::link_valid_lookup(changed, effective_desc) {
                restore_on_fail(self, restore_heap);
                return false;
            }
            if key.lod > 0 {
                for child in child_page_keys(key) {
                    if let Some(child_desc) = effective_desc(child)
                        && !Self::link_valid_lookup(child_desc, effective_desc)
                    {
                        restore_on_fail(self, restore_heap);
                        return false;
                    }
                }
            }
        }

        // Assign lowest free slots to surviving new pages in canonical key order.
        let mut available_slots: BTreeSet<usize> = self.free_slots.clone();
        for &(_, slot, _) in &evicted_existing {
            available_slots.insert(slot);
        }
        let mut next_fresh = self.next_slot;
        let mut assigned_new: Vec<(PageKey, usize, ResidentPageDescription, u64)> = Vec::new();
        for &key in incoming.keys() {
            if evicted_keys.contains(&key) {
                continue;
            }
            let Some(&(desc, touched)) = pending_new.get(&key) else {
                continue;
            };
            let slot = if let Some(s) = available_slots.pop_first() {
                s
            } else if next_fresh < self.config.resident_page_capacity {
                let s = next_fresh;
                next_fresh += 1;
                s
            } else {
                restore_on_fail(self, restore_heap);
                return false;
            };
            assigned_new.push((key, slot, desc, touched));
        }

        let table_changed = !evicted_existing.is_empty()
            || !assigned_new.is_empty()
            || updated_existing.iter().any(|(&key, &(slot, desc))| {
                !evicted_keys.contains(&key)
                    && self.slots[slot].as_ref().unwrap().description != desc
            });

        let mut changes: BTreeMap<usize, Option<ResidentPageDescription>> = evicted_existing
            .iter()
            .map(|&(_, slot, _)| (slot, None))
            .collect();
        for (&key, &(slot, desc)) in &updated_existing {
            if !evicted_keys.contains(&key) {
                changes.insert(slot, Some(desc));
            }
        }
        for &(_, slot, desc, _) in &assigned_new {
            changes.insert(slot, Some(desc));
        }
        let changes: Vec<_> = changes.into_iter().collect();

        #[cfg(test)]
        let reference = audit_full_pool.then(|| {
            let mut proposed = tests::build_proposed_map(
                &self.slots,
                &self.ordered_keys,
                self.config.resident_page_capacity,
                &updated_existing,
                &pending_new,
                &evicted_keys,
            );
            for &(key, slot, _, _) in &assigned_new {
                proposed.get_mut(&key).unwrap().resident_slot = slot;
            }
            tests::full_pool_payload_reference(self, &proposed)
        });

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
            restore_on_fail(self, restore_heap);
            return false;
        };

        // Commit all validated changes in place.
        let mut newly_became_leaves: Vec<usize> = Vec::new();
        let mut reparented = false;
        let mut dirty_parents: Vec<usize> = Vec::new();
        for &(key, slot, touched) in &evicted_existing {
            let removed = self.slots[slot].take().unwrap();
            self.slot_by_key.remove(&key);
            self.ordered_keys.remove(&key);
            if let Some(parent_slot) = removed.parent_slot
                && let Some(parent) = self.slots[parent_slot].as_mut()
            {
                let ord = removed.description.parent.child_ordinal as usize;
                if parent.child_slots[ord] == Some(slot) {
                    parent.child_slots[ord] = None;
                    parent.child_count -= 1;
                    dirty_parents.push(parent_slot);
                    if parent.child_count == 0 {
                        newly_became_leaves.push(parent_slot);
                    }
                }
            }
            if touched != 0 {
                self.retired_touches.insert(key, touched);
            }
        }
        for (&key, &(slot, desc)) in &updated_existing {
            if evicted_keys.contains(&key) {
                continue;
            }
            let page = self.slots[slot].as_mut().unwrap();
            let old_parent_slot = page.parent_slot;
            let old_ord = page.description.parent.child_ordinal as usize;
            let old_parent_key = page.description.parent.parent;
            page.description = desc;
            if old_parent_key != desc.parent.parent {
                reparented = true;
                if let Some(p_slot) = old_parent_slot
                    && let Some(parent) = self.slots[p_slot].as_mut()
                    && parent.child_slots[old_ord] == Some(slot)
                {
                    parent.child_slots[old_ord] = None;
                    parent.child_count -= 1;
                    dirty_parents.push(p_slot);
                    if parent.child_count == 0 {
                        newly_became_leaves.push(p_slot);
                    }
                }
                self.slots[slot].as_mut().unwrap().parent_slot = None;
            }
        }
        self.next_slot = self.next_slot.max(next_fresh);
        if self.slots.len() < self.next_slot {
            self.slots.resize_with(self.next_slot, || None);
        }
        for &(key, slot, desc, touched) in &assigned_new {
            self.slots[slot] = Some(ResidentPage {
                description: desc,
                resident_slot: slot,
                parent_slot: None,
                child_slots: [None; 8],
                child_count: 0,
                last_touched: touched,
            });
            self.slot_by_key.insert(key, slot);
            self.ordered_keys.insert(key, slot);
        }
        // Attach parent links for all surviving incoming pages.
        for (&key, &(slot, _)) in &updated_existing {
            if evicted_keys.contains(&key) {
                continue;
            }
            let link = self.slots[slot].as_ref().unwrap().description.parent;
            if let Some(parent_key) = link.parent {
                let p_slot = self.slot_by_key[&parent_key];
                self.slots[slot].as_mut().unwrap().parent_slot = Some(p_slot);
                let parent = self.slots[p_slot].as_mut().unwrap();
                let ord = link.child_ordinal as usize;
                if parent.child_slots[ord].replace(slot).is_none() {
                    parent.child_count += 1;
                }
            }
        }
        for &(_, slot, desc, _) in &assigned_new {
            if let Some(parent_key) = desc.parent.parent {
                let p_slot = self.slot_by_key[&parent_key];
                self.slots[slot].as_mut().unwrap().parent_slot = Some(p_slot);
                let parent = self.slots[p_slot].as_mut().unwrap();
                let ord = desc.parent.child_ordinal as usize;
                if parent.child_slots[ord].replace(slot).is_none() {
                    parent.child_count += 1;
                }
            }
        }
        self.free_slots = available_slots;

        if let Some(mut heap) = self.leaf_heap.take() {
            for rank in restore_heap {
                if let Some(page) = self.resident_get(&rank.key)
                    && page.child_count == 0
                {
                    heap.push(Reverse(self.eviction_rank(&page.description, page.last_touched)));
                }
            }
            for slot in newly_became_leaves {
                if let Some(page) = self.slots[slot].as_ref()
                    && page.child_count == 0
                {
                    heap.push(Reverse(self.eviction_rank(&page.description, page.last_touched)));
                }
            }
            for (&key, &(slot, _)) in &updated_existing {
                if !evicted_keys.contains(&key)
                    && let Some(page) = self.slots[slot].as_ref()
                    && page.child_count == 0
                {
                    heap.push(Reverse(self.eviction_rank(&page.description, page.last_touched)));
                }
            }
            for &(_, slot, _, _) in &assigned_new {
                if let Some(page) = self.slots[slot].as_ref()
                    && page.child_count == 0
                {
                    heap.push(Reverse(self.eviction_rank(&page.description, page.last_touched)));
                }
            }
            self.leaf_heap = Some(heap);
        }

        if !moves.is_empty() {
            self.dirty_overflow = true;
            self.dirty_slots.clear();
            self.payload_moves.push(moves);
        } else if reparented {
            // Reparenting can change reachability of entire subtrees; force full sync.
            self.dirty_overflow = true;
            self.dirty_slots.clear();
        } else {
            for &(_, slot, _) in &evicted_existing {
                self.record_dirty_slot(slot);
            }
            for p_slot in dirty_parents {
                self.record_dirty_slot(p_slot);
            }
            for (&key, &(slot, _)) in &updated_existing {
                if !evicted_keys.contains(&key) {
                    self.record_dirty_slot(slot);
                }
            }
            for &(_, slot, _, _) in &assigned_new {
                self.record_dirty_slot(slot);
                if let Some(p_slot) = self.slots[slot].as_ref().unwrap().parent_slot {
                    self.record_dirty_slot(p_slot);
                }
            }
        }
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
    /// Time complexity: O(N) for `N = resident_count`.
    pub fn page_table(&self) -> Vec<PageTableEntry> {
        self.ordered_keys
            .values()
            .map(|&slot| {
                let p = self.slots[slot].as_ref().unwrap();
                PageTableEntry {
                    key: p.description.key,
                    revision: p.description.revision,
                    resident_slot: p.resident_slot,
                    payload_word_offset: self
                        .payload
                        .offset(p.resident_slot)
                        .expect("Resident pages own payload storage"),
                    parent_slot: p.parent_slot,
                    child_slots: p.child_slots,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn build_proposed_map(
        slots: &[Option<ResidentPage>],
        ordered_keys: &BTreeMap<PageKey, usize>,
        resident_page_capacity: usize,
        updated_existing: &FastHashMap<PageKey, (usize, ResidentPageDescription)>,
        pending_new: &FastHashMap<PageKey, (ResidentPageDescription, u64)>,
        evicted_keys: &FastHashSet<PageKey>,
    ) -> BTreeMap<PageKey, ResidentPage> {
        let mut proposed = BTreeMap::new();
        for (&key, &slot) in ordered_keys {
            if evicted_keys.contains(&key) {
                continue;
            }
            let mut page = slots[slot].as_ref().unwrap().clone();
            if let Some(&(_, desc)) = updated_existing.get(&key) {
                page.description = desc;
            }
            proposed.insert(key, page);
        }
        for (&key, &(desc, last_touched)) in pending_new {
            if evicted_keys.contains(&key) {
                continue;
            }
            proposed.insert(
                key,
                ResidentPage {
                    description: desc,
                    resident_slot: resident_page_capacity,
                    parent_slot: None,
                    child_slots: [None; 8],
                    child_count: 0,
                    last_touched,
                },
            );
        }
        proposed
    }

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
            .slots
            .iter()
            .flatten()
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
                    .ordered_keys
                    .iter()
                    .map(|(key, &slot)| {
                        let page = cache.slots[slot].as_ref().unwrap();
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
                    cache.requests.iter().copied().collect::<BTreeSet<_>>(),
                    cache.ordered_requests.clone(),
                    cache.next_request,
                ),
                (
                    cache
                        .retired_touches
                        .iter()
                        .map(|(&k, &v)| (k, v))
                        .collect::<BTreeMap<_, _>>(),
                    cache.worst_leaf,
                ),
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
            .ordered_keys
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
        assert_eq!(table.len(), cache.resident_count());
        for (entry, (key, &slot)) in table.iter().zip(&cache.ordered_keys) {
            let resident = cache.slots[slot].as_ref().unwrap();
            assert_eq!(entry.key, *key);
            assert_eq!(entry.revision, resident.description.revision);
            assert_eq!(entry.resident_slot, resident.resident_slot);
            assert_eq!(
                entry.parent_slot,
                resident
                    .description
                    .parent
                    .parent
                    .map(|parent| cache.resident_get(&parent).unwrap().resident_slot)
            );
            let mut expected_children = [None; 8];
            if key.lod > 0 {
                for child in child_page_keys(*key) {
                    if let Some(page) = cache.resident_get(&child)
                        && page.description.parent.parent == Some(*key)
                    {
                        expected_children[page.description.parent.child_ordinal as usize] =
                            Some(page.resident_slot);
                    }
                }
            }
            assert_eq!(entry.child_slots, expected_children);
            assert_eq!(
                resident.child_count as usize,
                expected_children.iter().flatten().count()
            );
        }
        if let Some(bound) = cache.worst_leaf {
            let actual = table
                .iter()
                .filter(|page| page.child_slots.iter().all(Option::is_none))
                .map(|page| cache.resident_get(&page.key).unwrap())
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
                .resident_get(&a.key)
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
                    .ordered_keys
                    .iter()
                    .map(|(key, &slot)| {
                        let page = cache.slots[slot].as_ref().unwrap();
                        (*key, page.description, page.resident_slot)
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                snapshot(&incremental),
                snapshot(&reference),
                "transaction {step}"
            );
            let slots: BTreeSet<_> = incremental
                .slots
                .iter()
                .flatten()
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
        let touched = cache.resident_get(&near_child).unwrap();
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
                c.ordered_keys
                    .iter()
                    .map(|(key, &slot)| {
                        let p = c.slots[slot].as_ref().unwrap();
                        (*key, p.description, p.resident_slot)
                    })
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
            let bounded_map: BTreeMap<_, _> = bounded
                .ordered_keys
                .iter()
                .map(|(&k, &slot)| (k, bounded.slots[slot].as_ref().unwrap().clone()))
                .collect();
            assert_eq!(
                bounded.payload.used_units(),
                full_pool_payload_units(&bounded_map)
            );
            for (key, page) in &bounded_map {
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
