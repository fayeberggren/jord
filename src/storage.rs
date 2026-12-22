//! Storage for built sectors in memory the GPU reads.
//!
//! Workers write finished sectors straight into mapped blocks. A sector's address on
//! the GPU goes into the table.

use crate::tree::NODE_WORDS;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Mutex,
};

const UNIT_WORDS: usize = NODE_WORDS;
const BLOCK_UNITS: u32 = 1 << 21;
/// The last unit of a block stays empty, because the shaders read a whole node even where
/// only the word of a leaf is stored. It also keeps places of different blocks apart.
const USED_UNITS: u32 = BLOCK_UNITS - 1;
pub const BLOCK_BYTES: usize = (BLOCK_UNITS as usize) * UNIT_WORDS * 8;

/// Mapped memory, as the CPU and the GPU address it.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub words: *mut u64,
    pub address: u64,
}
// SAFETY: mapped memory has no thread affinity, and `SectorStorage` hands every place
// to exactly one writer.
unsafe impl Send for Place {}

/// Provides blocks of [`BLOCK_BYTES`] that stay valid for as long as the provider lives.
pub trait BlockMemory: Send {
    /// `None` when no more memory should be used.
    fn allocate_block(&self) -> Option<Place>;
}

/// The place of a stored sector. Returned to [`SectorStorage::free`] once no frame reads it.
#[derive(Debug)]
pub struct Allocation {
    place: Place,
    units: u32,
}
impl Allocation {
    /// On the GPU.
    pub fn address(&self) -> u64 {
        self.place.address
    }
    /// The address behind it.
    fn end(&self) -> u64 {
        self.address() + self.units as u64 * UNIT_WORDS as u64 * 8
    }
    /// Cuts off everything but the first `units`.
    fn split_off(&mut self, units: u32) -> Self {
        assert!(units <= self.units);
        let place = Place {
            // SAFETY: that many units belong to this place.
            words: unsafe { self.place.words.add(units as usize * UNIT_WORDS) },
            address: self.address() + units as u64 * UNIT_WORDS as u64 * 8,
        };
        let units = std::mem::replace(&mut self.units, units) - units;
        Self { place, units }
    }
}

/// Dropped sectors that frames in flight may still read.
#[derive(Default)]
pub struct Retired {
    submitted: u64,
    /// With the number of frames that have to complete first.
    sectors: VecDeque<(u64, Allocation)>,
}
impl Retired {
    /// Takes in how far the frames are, and frees what none of them reads any more.
    /// O(freed sectors * log free places).
    pub fn advance(&mut self, submitted: u64, completed: u64, storage: &SectorStorage) {
        self.submitted = submitted;
        while (self.sectors.front()).is_some_and(|(frame, _)| *frame <= completed) {
            let (_, allocation) = self.sectors.pop_front().unwrap();
            storage.free(allocation);
        }
    }
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.sectors.is_empty()
    }
    /// Frames that may read what is dropped now.
    pub fn submitted(&self) -> u64 {
        self.submitted
    }
    /// O(dropped sectors).
    pub fn extend(&mut self, dropped: impl Iterator<Item = Allocation>) {
        let frame = self.submitted;
        self.sectors
            .extend(dropped.map(|allocation| (frame, allocation)));
    }
}

/// Memory without a sector. Places next to each other are always joined into one.
#[derive(Default)]
struct FreePlaces {
    by_address: BTreeMap<u64, Allocation>,
    /// The units and the address of each.
    by_size: BTreeSet<(u32, u64)>,
}
impl FreePlaces {
    /// O(log places).
    fn insert(&mut self, mut place: Allocation) {
        let before = self.by_address.range(..place.address()).next_back();
        if let Some((&address, before)) = before
            && before.end() == place.address()
        {
            let units = place.units;
            place = self.remove(address);
            place.units += units;
        }
        if self.by_address.contains_key(&place.end()) {
            place.units += self.remove(place.end()).units;
        }
        self.by_size.insert((place.units, place.address()));
        self.by_address.insert(place.address(), place);
    }
    /// O(log places).
    fn remove(&mut self, address: u64) -> Allocation {
        let place = self.by_address.remove(&address).unwrap();
        self.by_size.remove(&(place.units, address));
        place
    }
    /// Takes a part of the smallest place that is large enough. O(log places).
    fn take(&mut self, units: u32) -> Option<Allocation> {
        let &(_, address) = self.by_size.range((units, 0)..).next()?;
        let mut place = self.remove(address);
        let rest = place.split_off(units);
        if rest.units > 0 {
            self.insert(rest);
        }
        Some(place)
    }
}

pub struct SectorStorage {
    /// Never locked for long, because the render thread frees sectors.
    free: Mutex<FreePlaces>,
    /// Locked while the driver allocates a block.
    memory: Mutex<Box<dyn BlockMemory>>,
}
impl SectorStorage {
    pub fn new(memory: Box<dyn BlockMemory>) -> Self {
        Self {
            free: Mutex::default(),
            memory: Mutex::new(memory),
        }
    }

    /// Copies a sector into GPU memory; `None` when memory is exhausted.
    /// O(words + log free places).
    pub fn store(&self, words: &[u64]) -> Option<Allocation> {
        let allocation = self.reserve(words.len().div_ceil(UNIT_WORDS) as u32)?;
        // SAFETY: the reserved place is mapped, at least as long as `words`, and
        // belongs to this call alone until it is freed. The fence makes
        // write-combined stores visible before the address is handed on.
        unsafe {
            std::ptr::copy_nonoverlapping(words.as_ptr(), allocation.place.words, words.len());
            #[cfg(target_arch = "x86_64")]
            std::arch::x86_64::_mm_sfence();
        }
        Some(allocation)
    }

    /// The caller guarantees that the GPU no longer reads the sector.
    /// O(log free places).
    pub fn free(&self, allocation: Allocation) {
        // Whoever still reads the sector in a test finds nonsense.
        #[cfg(test)]
        // SAFETY: the place is mapped, and nobody may read it any more.
        unsafe {
            allocation.place.words.write_bytes(0xff, UNIT_WORDS);
        }
        self.free.lock().unwrap().insert(allocation);
    }

    /// O(log free places).
    fn reserve(&self, units: u32) -> Option<Allocation> {
        assert!(units <= USED_UNITS, "a sector never fills a block");
        let take = || self.free.lock().unwrap().take(units);
        take().or_else(|| {
            let memory = self.memory.lock().unwrap();
            // Another worker may have got a block in the meantime.
            take().or_else(|| {
                let block = Allocation {
                    place: memory.allocate_block()?,
                    units: USED_UNITS,
                };
                let mut free = self.free.lock().unwrap();
                free.insert(block);
                free.take(units)
            })
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    /// Host memory standing in for the GPU's, addressed by its own pointer.
    pub struct HostMemory {
        remaining: Mutex<usize>,
    }
    impl BlockMemory for HostMemory {
        fn allocate_block(&self) -> Option<Place> {
            let mut remaining = self.remaining.lock().unwrap();
            *remaining = remaining.checked_sub(1)?;
            let layout = std::alloc::Layout::from_size_align(BLOCK_BYTES + (1 << 20), 64).unwrap();
            // Room behind the block lets `read` overshoot the last sector.
            // SAFETY: the layout is not empty. Tests leak the block on purpose:
            // its pages stay untouched except where sectors were written.
            let words = unsafe { std::alloc::alloc_zeroed(layout) }.cast::<u64>();
            assert!(!words.is_null());
            Some(Place {
                words,
                address: words as u64,
            })
        }
    }
    pub fn host_storage(blocks: usize) -> SectorStorage {
        SectorStorage::new(Box::new(HostMemory {
            remaining: Mutex::new(blocks),
        }))
    }
    /// Takes all free memory of a storage, in ever smaller places.
    pub fn exhaust(storage: &SectorStorage) -> Vec<Allocation> {
        let words = vec![0; UNIT_WORDS << 15];
        let store = |shift| storage.store(&words[..UNIT_WORDS << shift]);
        (0..=15)
            .rev()
            .flat_map(|shift| std::iter::from_fn(move || store(shift)))
            .collect()
    }
    /// Reads `count` words of a stored sector the way the shader addresses it.
    pub fn read(entry: u64, count: usize) -> &'static [u64] {
        // SAFETY: the entry names a live allocation in a block of [`HostMemory`] with
        // at least `count` words behind it. Blocks are never unmapped.
        unsafe { std::slice::from_raw_parts(entry as *const u64, count) }
    }

    #[test]
    fn sectors_keep_their_contents_while_others_come_and_go() {
        let storage = host_storage(1);
        let sector = |seed: u64, len: usize| (0..len as u64).map(|i| i ^ seed << 32).collect();
        let mut live: Vec<(Allocation, Vec<u64>)> = Vec::new();
        for i in 0..2000u64 {
            let words: Vec<u64> = sector(i, 1 + (i * 7919 % 4001) as usize);
            let allocation = storage.store(&words).unwrap();
            assert_ne!(allocation.address(), 0);
            live.push((allocation, words));
            if i % 3 == 0 {
                let (allocation, _) = live.swap_remove((i as usize * 31) % live.len());
                storage.free(allocation);
            }
        }
        for (allocation, words) in &live {
            assert_eq!(read(allocation.address(), words.len()), words);
        }
        // Freed in any order, the places become one again.
        for (allocation, _) in live {
            storage.free(allocation);
        }
        let everything = vec![1; USED_UNITS as usize * UNIT_WORDS];
        assert!(storage.store(&everything).is_some());
        assert!(storage.store(&[1]).is_none());
    }

    #[test]
    fn exhausted_memory_is_reported_and_recovers_after_a_free() {
        let storage = host_storage(1);
        let words = vec![7; 200_000];
        let mut live = Vec::new();
        while let Some(allocation) = storage.store(&words) {
            live.push(allocation);
        }
        assert!(live.len() > 30);
        storage.free(live.pop().unwrap());
        assert!(storage.store(&words).is_some());
        assert!(storage.store(&words).is_none());
    }

    #[test]
    fn a_large_sector_fits_where_small_ones_were() {
        let storage = host_storage(1);
        let small: Vec<_> = std::iter::from_fn(|| storage.store(&[7; 4000])).collect();
        let (freed, kept): (Vec<_>, Vec<_>) =
            (small.into_iter().enumerate()).partition(|(i, _)| *i < 20);
        assert!(!kept.is_empty());
        assert!(storage.store(&[7; 80_000]).is_none());
        for (_, allocation) in freed {
            storage.free(allocation);
        }
        assert!(storage.store(&[7; 80_000]).is_some());
    }
}
