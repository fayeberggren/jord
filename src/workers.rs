//! Builds sectors in the background: the queue of jobs and the threads that do them.

use crate::{
    bits::set_bits,
    sector::{
        ColumnSource, SectorBuilder, SectorColumn, SectorContent, root_slab, vertical_extent,
    },
    storage::{Allocation, SectorStorage},
    streaming::{sector_y, torus},
    world::World,
};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    sync::{Condvar, Mutex, RwLock, mpsc::Sender},
};

/// The world and the number of edits made to it.
pub struct Edited {
    pub world: World,
    pub edits: u64,
}

/// Jobs are done in ascending order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Job {
    /// Boxes that only grow come last, then nearest sectors of the finest level first.
    pub priority: (bool, u32, i64),
    pub revision: u64,
    pub column: SectorColumn,
    /// No sector that has to be built is below this one.
    pub bottom: i64,
    /// A bit for each row of the torus that has to be built.
    pub rows: u64,
    /// Whether this replaces sectors that an edit has changed.
    pub is_edit: bool,
}

pub struct BuiltColumn {
    pub job: Job,
    /// Number of edits the sectors include.
    pub edits: u64,
    /// The rows of the job that are not air, as [`Job::rows`] has them.
    pub occupied: u64,
    pub trees: Vec<Tree>,
    /// The rows that did not fit in memory.
    pub failed: u64,
}

/// A stored sector with a tree.
pub struct Tree {
    /// Row in the column's torus.
    pub row: u32,
    pub allocation: Allocation,
    pub slab: u64,
    /// Voxel rows of the sector that hold everything solid.
    pub occupied: [u32; 2],
}

/// The jobs that no worker has begun.
#[derive(Default)]
pub struct Queue {
    state: Mutex<QueueState>,
    /// Told when there are jobs, or will be none any more.
    changed: Condvar,
}
#[derive(Default)]
struct QueueState {
    pending: BinaryHeap<Reverse<Job>>,
    is_closed: bool,
}
impl Queue {
    /// Leaves jobs to the workers. O(jobs * log pending jobs).
    pub fn submit(&self, jobs: Vec<Job>) {
        let jobs = jobs.into_iter().map(Reverse);
        self.state.lock().unwrap().pending.extend(jobs);
        self.changed.notify_all();
    }
    /// Waits for the first job; `None` once the queue is closed. O(log pending jobs).
    fn next(&self) -> Option<Job> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.is_closed {
                return None;
            }
            match state.pending.pop() {
                Some(Reverse(job)) => return Some(job),
                None => state = self.changed.wait(state).unwrap(),
            }
        }
    }
    /// Drops the jobs of a target that no worker has begun, and counts them.
    /// O(pending jobs).
    pub fn cancel(&self, revision: u64) -> usize {
        let mut state = self.state.lock().unwrap();
        let before = state.pending.len();
        state
            .pending
            .retain(|Reverse(job)| job.revision != revision);
        before - state.pending.len()
    }
    /// Sends the workers home once they have finished what they are doing.
    pub fn close(&self) {
        self.state.lock().unwrap().is_closed = true;
        self.changed.notify_all();
    }
}

/// Builds the sectors of one job after the other until the queue is closed. `notify` runs
/// whenever a result has been sent.
pub fn work(
    queue: &Queue,
    world: &RwLock<Edited>,
    storage: &SectorStorage,
    results: &Sender<BuiltColumn>,
    notify: &(impl Fn() + ?Sized),
) {
    yield_to_other_programs();
    let mut builder = SectorBuilder::default();
    while let Some(job) = queue.next() {
        let (source, edits) = {
            let edited = world.read().unwrap();
            // The same rows, but with the one of the sector at the bottom as bit 0.
            let rows = job.rows.rotate_right(torus(job.bottom) as u32);
            let sectors_y = job.bottom..job.bottom + i64::from(rows.ilog2() + 1);
            let source = ColumnSource::capture(&edited.world, job.column, sectors_y);
            (source, edited.edits)
        };
        let mut sectors = builder.begin(source);
        let mut built = BuiltColumn {
            edits,
            occupied: 0,
            trees: Vec::new(),
            failed: 0,
            job,
        };
        for row in set_bits(built.job.rows) {
            match sectors.build(sector_y(built.job.bottom, row)) {
                SectorContent::Air => continue,
                SectorContent::Solid => {}
                SectorContent::Tree(words) => match storage.store(words) {
                    Some(allocation) => built.trees.push(Tree {
                        row,
                        allocation,
                        slab: root_slab(words),
                        occupied: vertical_extent(words),
                    }),
                    None => built.failed |= 1 << row,
                },
            }
            built.occupied |= 1 << row;
        }
        if results.send(built).is_err() {
            return;
        }
        notify();
    }
}

/// Lowers this thread's priority so world generation never competes with the
/// desktop or the render thread.
fn yield_to_other_programs() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, priority: i32) -> i32;
        }
        // SAFETY: a plain system call; on Linux it applies to this thread only.
        // A failure leaves the normal priority, which is harmless.
        unsafe { setpriority(0, 0, 10) };
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const BELOW_NORMAL: i32 = -1;
        // SAFETY: plain system calls on this thread. A failure is harmless.
        unsafe { SetThreadPriority(GetCurrentThread(), BELOW_NORMAL) };
    }
}
