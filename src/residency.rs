use crate::voxel_hierarchy::{MAXIMUM_LOD, PageKey, child_page_keys, page_bounds};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Copy, Debug)]
pub struct ResidencyConfig {
    pub physical_page_capacity: usize,
    pub request_capacity: usize,
    pub bytes_per_page: usize,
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
    pub revision: u64,
    pub child_revisions: [u64; 8],
    pub parent: ParentLink,
}
#[derive(Clone, Copy, Debug)]
pub struct PageTableEntry {
    pub key: PageKey,
    pub revision: u64,
    pub physical_slot: usize,
    pub parent_slot: Option<usize>,
    pub child_slots: [Option<usize>; 8],
}
#[derive(Clone)]
struct ResidentPage {
    description: ResidentPageDescription,
    physical_slot: usize,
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
    requests: BTreeSet<PageKey>,
    ordered_requests: Vec<PageKey>,
    next_request: usize,
    last_touched: BTreeMap<PageKey, u64>,
    frame: u64,
}
impl ResidencyCache {
    pub fn new(config: ResidencyConfig) -> Self {
        assert!(
            config.physical_page_capacity > 0
                && config.request_capacity > 0
                && config.bytes_per_page > 0
        );
        config
            .physical_page_capacity
            .checked_mul(config.bytes_per_page)
            .expect("Page pool byte overflow");
        Self {
            config,
            focus: Default::default(),
            resident: BTreeMap::new(),
            requests: BTreeSet::new(),
            ordered_requests: Vec::new(),
            next_request: 0,
            last_touched: BTreeMap::new(),
            frame: 0,
        }
    }
    pub fn pool_byte_budget(&self) -> usize {
        self.config.physical_page_capacity * self.config.bytes_per_page
    }
    pub fn capacity(&self) -> usize {
        self.config.physical_page_capacity
    }
    pub fn resident_count(&self) -> usize {
        self.resident.len()
    }
    pub fn request_count(&self) -> usize {
        self.requests.len()
    }
    pub fn contains(&self, key: PageKey) -> bool {
        self.resident.contains_key(&key)
    }
    pub fn physical_slot(&self, key: PageKey) -> Option<usize> {
        self.resident.get(&key).map(|p| p.physical_slot)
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
        self.focus = focus;
        self.requests.clear();
        self.ordered_requests.clear();
        self.next_request = 0;
        self.frame += 1;
        self.last_touched
            .retain(|k, _| self.resident.contains_key(k));
    }
    pub fn touch(&mut self, key: PageKey) {
        if self.contains(key) {
            self.last_touched.insert(key, self.frame);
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
    fn eviction_rank(&self, key: PageKey, page: &ResidentPage) -> EvictionRank {
        EvictionRank {
            key,
            root: page.description.parent.parent.is_none(),
            distance: self.distance(key),
            last_touched: *self.last_touched.get(&key).unwrap_or(&0),
        }
    }
    fn update(&mut self, pages: &[ResidentPageDescription], require_all: bool) -> bool {
        if pages.iter().all(|d| {
            self.resident
                .get(&d.key)
                .is_some_and(|p| p.description == *d)
        }) {
            return true;
        }
        let mut proposed = self.resident.clone();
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
                    physical_slot: self.config.physical_page_capacity,
                });
        }
        if proposed.len() > self.config.physical_page_capacity {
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
                .map(|(k, p)| self.eviction_rank(*k, p))
                .collect();
            while proposed.len() > self.config.physical_page_capacity {
                let Some(eviction) = leaves.pop_first() else {
                    return false;
                };
                let removed = proposed
                    .remove(&eviction.key)
                    .expect("Eviction candidate must be resident");
                counts.remove(&eviction.key);
                if let Some(parent) = removed.description.parent.parent
                    && let Some(n) = counts.get_mut(&parent)
                {
                    *n -= 1;
                    if *n == 0 && !protected.contains(&parent) {
                        leaves.insert(self.eviction_rank(parent, &proposed[&parent]));
                    }
                }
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
        let mut used = vec![false; self.config.physical_page_capacity];
        for page in proposed.values() {
            if page.physical_slot < used.len() {
                used[page.physical_slot] = true;
            }
        }
        let mut next = 0;
        for page in proposed.values_mut() {
            if page.physical_slot < used.len() {
                continue;
            }
            while next < used.len() && used[next] {
                next += 1;
            }
            if next == used.len() {
                return false;
            }
            page.physical_slot = next;
            used[next] = true;
        }
        self.resident = proposed;
        true
    }
    pub fn publish(&mut self, pages: &[ResidentPageDescription]) -> bool {
        self.update(pages, true)
    }
    pub fn admit(&mut self, pages: &[ResidentPageDescription]) -> Vec<PageKey> {
        if !self.update(pages, false) {
            return Vec::new();
        }
        pages
            .iter()
            .filter(|p| self.contains(p.key))
            .map(|p| p.key)
            .collect()
    }
    pub fn page_table(&self) -> Vec<PageTableEntry> {
        let mut slot_to_index = vec![usize::MAX; self.config.physical_page_capacity];
        let mut table: Vec<_> = self
            .resident
            .iter()
            .enumerate()
            .map(|(i, (key, p))| {
                slot_to_index[p.physical_slot] = i;
                PageTableEntry {
                    key: *key,
                    revision: p.description.revision,
                    physical_slot: p.physical_slot,
                    parent_slot: None,
                    child_slots: [None; 8],
                }
            })
            .collect();
        for (i, p) in self.resident.values().enumerate() {
            if let Some(parent) = p.description.parent.parent {
                let parent_slot = self.resident[&parent].physical_slot;
                table[i].parent_slot = Some(parent_slot);
                table[slot_to_index[parent_slot]].child_slots
                    [p.description.parent.child_ordinal as usize] = Some(p.physical_slot);
            }
        }
        table
    }
}
