//! Builds sectors in the background: the queue of jobs and the threads that do them.

use crate::{
    bits::set_bits,
    sector::{
        ColumnSource, SectorBuilder, SectorColumn, SectorContent, root_slab, vertical_extent,
    },
    storage::{Allocation, SectorStorage},
    torus,
    world::World,
};
use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc, Condvar, Mutex, RwLock, Weak,
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
};

/// Boxes that only grow come last, then the nearest columns of the finest level first.
pub type Priority = (bool, u32, i64);

/// Sectors above each other that have to be built.
pub struct ColumnJob {
    pub priority: Priority,
    pub column: SectorColumn,
    /// None of the sectors is below this one.
    pub bottom: i64,
    /// A bit for each row of the torus that has to be built.
    pub rows: u64,
    /// The box that the sectors are for, which cancels the job by going away. `None` if they
    /// replace what an edit has changed.
    pub target: Option<Weak<()>>,
}
impl ColumnJob {
    /// The sector that a row stands for.
    pub fn position(&self, row: u32) -> [i64; 3] {
        let SectorColumn { x, z, .. } = self.column;
        [x, torus::sector(self.bottom, row), z]
    }
    pub fn is_cancelled(&self) -> bool {
        (self.target.as_ref()).is_some_and(|target| target.strong_count() == 0)
    }
}

pub struct BuiltColumn {
    pub job: ColumnJob,
    /// The rows of the job that are not air, as [`ColumnJob::rows`] has them.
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

/// Threads that build sectors until this is dropped.
pub struct Workers {
    queue: Arc<Queue>,
    results: Receiver<BuiltColumn>,
    threads: Vec<JoinHandle<()>>,
}
impl Workers {
    /// `notify` runs on one of the threads whenever a result is waiting.
    pub fn new(
        count: usize,
        world: &Arc<RwLock<World>>,
        storage: &Arc<SectorStorage>,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let (sender, results) = mpsc::channel();
        let mut workers = Self {
            queue: Arc::default(),
            results,
            threads: Vec::new(),
        };
        let notify = Arc::new(notify);
        for index in 0..count.max(1) {
            let (queue, world, storage) = (workers.queue.clone(), world.clone(), storage.clone());
            let (sender, notify) = (sender.clone(), notify.clone());
            let thread = std::thread::Builder::new()
                .name(format!("jord-world-{index}"))
                .spawn(move || work(&queue, &world, &storage, &sender, &*notify))?;
            workers.threads.push(thread);
        }
        Ok(workers)
    }
    /// O(jobs * log pending jobs).
    pub fn submit(&self, jobs: Vec<ColumnJob>) {
        if !jobs.is_empty() {
            self.queue.submit(jobs);
        }
    }
    /// The next finished job, if there is one.
    pub fn finished(&self) -> Option<BuiltColumn> {
        self.results.try_recv().ok()
    }
}
impl Drop for Workers {
    fn drop(&mut self) {
        self.queue.close();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// The jobs that no worker has begun.
#[derive(Default)]
struct Queue {
    state: Mutex<QueueState>,
    /// Told when there are jobs, or will be none any more.
    changed: Condvar,
}
#[derive(Default)]
struct QueueState {
    /// In the order in which they are done: jobs of one priority as they came.
    pending: BTreeMap<(Priority, u64), ColumnJob>,
    /// Jobs submitted so far.
    count: u64,
    is_closed: bool,
}
impl Queue {
    /// O(jobs * log pending jobs).
    fn submit(&self, jobs: Vec<ColumnJob>) {
        let mut state = self.state.lock().unwrap();
        for job in jobs {
            state.count += 1;
            let place = (job.priority, state.count);
            state.pending.insert(place, job);
        }
        self.changed.notify_all();
    }
    /// Waits for the first job; `None` once the queue is closed. O(log pending jobs), also for
    /// each cancelled job that it finds first.
    fn next(&self) -> Option<ColumnJob> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.is_closed {
                return None;
            }
            match state.pending.pop_first() {
                Some((_, job)) if job.is_cancelled() => {}
                Some((_, job)) => return Some(job),
                None => state = self.changed.wait(state).unwrap(),
            }
        }
    }
    /// Sends the workers home once they have finished what they are doing.
    fn close(&self) {
        self.state.lock().unwrap().is_closed = true;
        self.changed.notify_all();
    }
}

/// Builds the sectors of one job after the other until the queue is closed. Each job costs
/// O(SECTOR_EDGE^2), and [`ColumnBuilder::build`](crate::sector::ColumnBuilder::build) for
/// each of its sectors.
fn work(
    queue: &Queue,
    world: &RwLock<World>,
    storage: &SectorStorage,
    results: &Sender<BuiltColumn>,
    notify: &(impl Fn() + ?Sized),
) {
    yield_to_other_programs();
    let mut builder = SectorBuilder::default();
    while let Some(job) = queue.next() {
        // The same rows, but with the one of the sector at the bottom as bit 0.
        let rows = job.rows.rotate_right(torus::slot(job.bottom) as u32);
        let sectors_y = job.bottom..job.bottom + i64::from(rows.ilog2() + 1);
        let source = ColumnSource::capture(&world.read().unwrap(), job.column, sectors_y);
        let mut sectors = builder.begin(source);
        let mut built = BuiltColumn {
            occupied: 0,
            trees: Vec::new(),
            failed: 0,
            job,
        };
        for row in set_bits(built.job.rows) {
            match sectors.build(torus::sector(built.job.bottom, row)) {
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
    unsafe extern "C" {
        fn setpriority(which: i32, who: u32, priority: i32) -> i32;
    }
    // SAFETY: a plain system call; on Linux it applies to this thread only.
    // A failure leaves the normal priority, which is harmless.
    unsafe { setpriority(0, 0, 10) };
}
