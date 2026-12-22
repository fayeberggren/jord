//! Storage for built sectors in memory the GPU reads.
//!
//! Workers write finished sectors straight into mapped blocks. A sector's address on
//! the GPU goes into the table.

use crate::tree::NODE_WORDS;
use std::{collections::VecDeque, sync::Mutex};

const UNIT_WORDS: usize = NODE_WORDS;
const BLOCK_UNITS: u32 = 1 << 21;
/// The last unit of a block stays empty, because the shaders read a whole node even where
/// only the word of a leaf is stored.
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
pub trait BlockMemory: Send + Sync {
    /// `None` when no more memory should be used.
    fn allocate_block(&self) -> Option<Place>;
}

/// A stored sector. Returned to [`SectorStorage::free`] once no frame reads it.
#[derive(Debug)]
pub struct Allocation {
    place: Place,
    class: u8,
}
impl Allocation {
    /// On the GPU.
    pub fn address(&self) -> u64 {
        self.place.address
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
    /// O(freed sectors).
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

/// The block that new places are cut from.
struct NewestBlock {
    place: Place,
    next_unit: u32,
}

pub struct SectorStorage {
    /// Freed places by size class. Never locked for long, because the render thread
    /// frees sectors.
    free: Mutex<Vec<Vec<Place>>>,
    /// Locked while the driver allocates a block.
    newest: Mutex<Option<NewestBlock>>,
    memory: Box<dyn BlockMemory>,
}
impl SectorStorage {
    pub fn new(memory: Box<dyn BlockMemory>) -> Self {
        Self {
            free: Mutex::default(),
            newest: Mutex::default(),
            memory,
        }
    }

    /// Copies a sector into GPU memory; `None` when memory is exhausted.
    /// O(words + size classes).
    pub fn store(&self, words: &[u64]) -> Option<Allocation> {
        let class = size_class(words.len().div_ceil(UNIT_WORDS) as u32);
        let (place, class) = self.reserve(class)?;
        // SAFETY: the reserved place is mapped, at least as long as `words`, and
        // belongs to this call alone until it is freed. The fence makes
        // write-combined stores visible before the address is handed on.
        unsafe {
            std::ptr::copy_nonoverlapping(words.as_ptr(), place.words, words.len());
            #[cfg(target_arch = "x86_64")]
            std::arch::x86_64::_mm_sfence();
        }
        Some(Allocation {
            place,
            class: class as u8,
        })
    }

    /// The caller guarantees that the GPU no longer reads the sector. O(1).
    pub fn free(&self, allocation: Allocation) {
        // Whoever still reads the sector in a test finds nonsense.
        #[cfg(test)]
        // SAFETY: the place is mapped, and nobody may read it any more.
        unsafe {
            allocation.place.words.write_bytes(0xff, UNIT_WORDS);
        }
        self.free.lock().unwrap()[allocation.class as usize].push(allocation.place);
    }

    /// A place for a sector of a class, and the class of that place: a larger one when
    /// no more memory is to be had. O(size classes).
    fn reserve(&self, class: usize) -> Option<(Place, usize)> {
        let units = class_units(class);
        assert!(units <= USED_UNITS, "a sector never fills a block");
        {
            let mut free = self.free.lock().unwrap();
            if free.len() <= class {
                free.resize_with(class + 1, Vec::new);
            }
            if let Some(place) = free[class].pop() {
                return Some((place, class));
            }
        }
        let mut newest = self.newest.lock().unwrap();
        if (newest.as_ref()).is_none_or(|block| block.next_unit + units > USED_UNITS) {
            let Some(place) = self.memory.allocate_block() else {
                drop(newest);
                let mut free = self.free.lock().unwrap();
                return (free.iter_mut().enumerate().skip(class))
                    .find_map(|(class, places)| Some((places.pop()?, class)));
            };
            *newest = Some(NewestBlock {
                place,
                next_unit: 0,
            });
        }
        let block = newest.as_mut()?;
        let word = block.next_unit as usize * UNIT_WORDS;
        block.next_unit += units;
        let place = Place {
            // SAFETY: `next_unit` stays within the block.
            words: unsafe { block.place.words.add(word) },
            address: block.place.address + word as u64 * 8,
        };
        Some((place, class))
    }
}

/// Smallest class holding `units`: eight classes per doubling, so at most an
/// eighth of an allocation is unused.
fn size_class(units: u32) -> usize {
    if units <= 8 {
        return units.max(1) as usize - 1;
    }
    let shift = (units - 1).ilog2() - 3;
    (shift as usize) * 8 + ((units - 1) >> shift) as usize
}
fn class_units(class: usize) -> u32 {
    if class < 8 {
        return class as u32 + 1;
    }
    let shift = class / 8 - 1;
    ((class % 8 + 8) as u32 + 1) << shift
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
    /// Takes all free memory of a storage, in places of every size a sector may need.
    pub fn exhaust(storage: &SectorStorage) -> Vec<Allocation> {
        let words = vec![0; BLOCK_BYTES / 64];
        let largest = size_class((words.len() / UNIT_WORDS) as u32);
        let store = |class| storage.store(&words[..class_units(class) as usize * UNIT_WORDS]);
        let one_each: Vec<_> = (0..=largest).filter_map(store).collect();
        let rest = (0..=largest).rev();
        let rest = rest.flat_map(|class| std::iter::from_fn(move || store(class)));
        one_each.into_iter().chain(rest).collect()
    }
    /// Reads `count` words of a stored sector the way the shader addresses it.
    pub fn read(entry: u64, count: usize) -> &'static [u64] {
        // SAFETY: the entry names a live allocation in a block of [`HostMemory`] with
        // at least `count` words behind it. Blocks are never unmapped.
        unsafe { std::slice::from_raw_parts(entry as *const u64, count) }
    }

    #[test]
    fn size_classes_are_tight_and_ordered() {
        for units in 1..100_000 {
            let class = size_class(units);
            assert!(class_units(class) >= units, "{units}");
            assert!(class == 0 || class_units(class - 1) < units, "{units}");
            assert!(class_units(class) <= units + units / 8 + 1, "{units}");
        }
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
    fn small_sectors_use_large_places_when_there_is_no_other_memory() {
        let storage = host_storage(1);
        let mut live = exhaust(&storage);
        assert!(storage.store(&[7; 100]).is_none());
        let is_large = |allocation: &Allocation| class_units(allocation.class as usize) > 10_000;
        let large = live.iter().position(is_large).unwrap();
        let entry = live[large].address();
        storage.free(live.swap_remove(large));
        let small = storage.store(&[7; 100]).unwrap();
        assert_eq!(small.address(), entry);
        // It is a large place again afterwards.
        storage.free(small);
        assert_eq!(storage.store(&[7; 40_000]).unwrap().address(), entry);
    }
}
