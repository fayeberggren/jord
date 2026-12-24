//! Builds sectors in the background: the queue of jobs and the threads that do them.

use crate::{
    bits::set_bits,
    globe::Map,
    level::{LEVELS, LevelBox},
    order,
    sector::{ColumnSource, Scene, SectorBuilder, SectorColumn, SectorContent},
    storage::{Allocation, SectorStorage},
    system::lower_priority,
    torus,
    tree::{root_slab, vertical_extent},
};
use std::{
    cmp::Reverse,
    io,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
};

const NICENESS: i32 = 10;

/// What is built first: the columns closest to the camera, each counted in sectors of its own
/// level. The rest of a level is stood in for by the next coarser one, whose voxels look the larger
/// there the closer that is. Of equally close ones, the coarser come first, as they show more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Priority {
    /// Columns between it and the camera, along x or z.
    ring: i64,
    level: Reverse<u32>,
    square_distance: i64,
}
impl Priority {
    /// For a camera in sectors of the level.
    pub fn new(level: u32, column: [i64; 2], camera: [f64; 3]) -> Self {
        let camera = [camera[0], camera[2]];
        let ways = [0, 1].map(|i| (column[i] - camera[i].floor() as i64).abs());
        let offset = [0, 1].map(|i| column[i] as f64 + 0.5 - camera[i]);
        Self {
            ring: ways[0].max(ways[1]),
            level: Reverse(level),
            square_distance: (offset[0] * offset[0] + offset[1] * offset[1]) as i64,
        }
    }
    /// The same order as a number, for columns of one level. All of these are within the torus
    /// around the camera, so that neither part is close to 32 bits long.
    fn within_level(&self) -> i64 {
        self.ring << 32 | self.square_distance
    }
}

/// Sectors above each other that have to be built.
pub struct ColumnJob {
    pub priority: Priority,
    pub column: SectorColumn,
    /// None of the sectors is below this one.
    pub bottom: i64,
    /// A bit for each row of the torus that has to be built.
    pub rows: u64,
}
impl ColumnJob {
    /// The sector that a row stands for.
    pub fn position(&self, row: u32) -> [i64; 3] {
        let SectorColumn { x, z, .. } = self.column;
        [x, torus::sector(self.bottom, row), z]
    }
    /// Those of its rows whose sectors lie in a box. O(rows).
    pub fn inside(&self, bounds: &LevelBox) -> u64 {
        set_bits(self.rows)
            .filter(|row| bounds.contains(self.position(*row)))
            .fold(0, |rows, row| rows | 1 << row)
    }
}

pub struct BuiltColumn {
    pub job: ColumnJob,
    /// The map that the sectors are part of.
    pub map: Map,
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
        scene: &Arc<RwLock<Scene>>,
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
        for index in 0..count {
            let (queue, scene, storage) = (workers.queue.clone(), scene.clone(), storage.clone());
            let (sender, notify) = (sender.clone(), notify.clone());
            let thread = std::thread::Builder::new()
                .name(format!("jord-world-{index}"))
                .spawn(move || work(&queue, &scene, &storage, &sender, &*notify))?;
            workers.threads.push(thread);
        }
        Ok(workers)
    }
    /// Adds jobs for a level that has none waiting. O(jobs * log jobs).
    pub fn submit(&self, level: usize, jobs: Vec<ColumnJob>) {
        if !jobs.is_empty() {
            self.queue.submit(level, jobs);
        }
    }
    /// Takes back all jobs of a level that no worker has begun. O(1).
    pub fn recall(&self, level: usize) -> Vec<ColumnJob> {
        self.queue.recall(level)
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
    /// Those of each level, the first one to be done last.
    waiting: [Vec<ColumnJob>; LEVELS],
    is_closed: bool,
}
impl QueueState {
    /// The first job. O(LEVELS).
    fn pop(&mut self) -> Option<ColumnJob> {
        (self.waiting.iter_mut())
            .filter(|jobs| !jobs.is_empty())
            .min_by_key(|jobs| jobs.last().map(|job| job.priority))
            .and_then(Vec::pop)
    }
}
impl Queue {
    /// O(jobs * log jobs).
    fn submit(&self, level: usize, mut jobs: Vec<ColumnJob>) {
        order::sort_by_key(&mut jobs, |job| -job.priority.within_level());
        let mut state = self.state.lock().unwrap();
        debug_assert!(state.waiting[level].is_empty());
        state.waiting[level] = jobs;
        self.changed.notify_all();
    }
    /// O(1).
    fn recall(&self, level: usize) -> Vec<ColumnJob> {
        std::mem::take(&mut self.state.lock().unwrap().waiting[level])
    }
    /// Waits for the first job; `None` once the queue is closed. O(LEVELS).
    fn next(&self) -> Option<ColumnJob> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.is_closed {
                return None;
            }
            match state.pop() {
                Some(job) => return Some(job),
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

/// Does one job after the other until the queue is closed.
fn work(
    queue: &Queue,
    scene: &RwLock<Scene>,
    storage: &SectorStorage,
    results: &Sender<BuiltColumn>,
    notify: &(impl Fn() + ?Sized),
) {
    // Building must not compete with the desktop or the main thread. If this fails, the
    // normal priority does no harm.
    let _ = lower_priority(NICENESS);
    let mut builder = SectorBuilder::default();
    while let Some(job) = queue.next() {
        if results
            .send(build(job, &mut builder, scene, storage))
            .is_err()
        {
            return;
        }
        notify();
    }
}
/// Builds the sectors of a job. O(SECTOR_EDGE^2), and
/// [`ColumnBuilder::build`](crate::sector::ColumnBuilder::build) for each of them.
fn build(
    job: ColumnJob,
    builder: &mut SectorBuilder,
    scene: &RwLock<Scene>,
    storage: &SectorStorage,
) -> BuiltColumn {
    // The same rows, but with the one of the sector at the bottom as bit 0.
    let rows = job.rows.rotate_right(torus::slot(job.bottom) as u32);
    let sectors_y = job.bottom..job.bottom + i64::from(rows.ilog2() + 1);
    let (source, map) = {
        let scene = scene.read().unwrap();
        let source = ColumnSource::capture(&scene, job.column, sectors_y);
        (source, scene.map)
    };
    let mut sectors = builder.begin(source);
    let mut built = BuiltColumn {
        map,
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
    built
}

#[cfg(test)]
impl Workers {
    /// Does up to so many jobs right here.
    pub fn build(
        &self,
        jobs: usize,
        scene: &RwLock<Scene>,
        storage: &SectorStorage,
    ) -> Vec<BuiltColumn> {
        let mut builder = SectorBuilder::default();
        let next = || self.queue.state.lock().unwrap().pop();
        std::iter::from_fn(next)
            .take(jobs)
            .map(|job| build(job, &mut builder, scene, storage))
            .collect()
    }
}
