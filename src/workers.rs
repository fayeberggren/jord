//! Builds columns in the background: the queue of jobs and the threads that do them.

use crate::{
    column::{ColumnWriter, Extent},
    cut::Wanted,
    sector::{ColumnSource, SectorBuilder, SectorColumn},
    storage::{Allocation, SectorStorage},
    system::lower_priority,
    world::World,
};
use std::{
    io,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
};

const NICENESS: i32 = 10;

pub struct Built {
    pub column: SectorColumn,
    pub version: u32,
    pub extent: Extent,
    /// `None` if it did not fit in memory.
    pub allocation: Option<Allocation>,
}

/// Threads that build columns until this is dropped.
pub struct Workers {
    queue: Arc<Queue>,
    results: Receiver<Built>,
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
        for index in 0..count {
            let (queue, world, storage) = (workers.queue.clone(), world.clone(), storage.clone());
            let (sender, notify) = (sender.clone(), notify.clone());
            let thread = std::thread::Builder::new()
                .name(format!("jord-world-{index}"))
                .spawn(move || work(&queue, &world, &storage, &sender, &*notify))?;
            workers.threads.push(thread);
        }
        Ok(workers)
    }
    /// Replaces all jobs that no worker has begun. Those that one is doing are left out.
    /// O(jobs * log jobs).
    pub fn replace(&self, jobs: impl Iterator<Item = Wanted>) {
        self.queue.replace(jobs);
    }
    /// The next finished job, if there is one. It can then be asked for again.
    pub fn finished(&self) -> Option<Built> {
        let built = self.results.try_recv().ok()?;
        self.queue.finish(&built);
        Some(built)
    }
    /// Whether a worker does something, or has done something that nobody has taken in.
    pub fn is_busy(&self) -> bool {
        !self.queue.state.lock().unwrap().begun.is_empty()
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

#[derive(Default)]
struct Queue {
    state: Mutex<QueueState>,
    /// Told when there are jobs, or will be none any more.
    changed: Condvar,
}
#[derive(Default)]
struct QueueState {
    /// The jobs that no worker has begun, the first one to be done last.
    waiting: Vec<Wanted>,
    /// Those that one has begun and nobody has taken in: as many as there are workers, and a few
    /// more.
    begun: Vec<Wanted>,
    is_closed: bool,
}
impl QueueState {
    /// The first job. O(1).
    fn pop(&mut self) -> Option<Wanted> {
        let job = self.waiting.pop()?;
        self.begun.push(job);
        Some(job)
    }
    /// Which one of those begun has a column in a version. O(workers).
    fn is_begun(&self, column: SectorColumn, version: u32) -> Option<usize> {
        (self.begun.iter()).position(|job| job.column == column && job.version == version)
    }
}
impl Queue {
    /// Puts others in the place of all that wait. O(jobs * (workers + log jobs)).
    fn replace(&self, jobs: impl Iterator<Item = Wanted>) {
        let mut state = self.state.lock().unwrap();
        state.waiting.clear();
        for job in jobs {
            if state.is_begun(job.column, job.version).is_none() {
                state.waiting.push(job);
            }
        }
        (state.waiting).sort_unstable_by(|a, b| a.priority.total_cmp(&b.priority));
        self.changed.notify_all();
    }
    /// O(workers).
    fn finish(&self, built: &Built) {
        let mut state = self.state.lock().unwrap();
        if let Some(index) = state.is_begun(built.column, built.version) {
            state.begun.swap_remove(index);
        }
    }
    /// Waits for the first job; `None` once the queue is closed.
    fn next(&self) -> Option<Wanted> {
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
    world: &RwLock<World>,
    storage: &SectorStorage,
    results: &Sender<Built>,
    notify: &(impl Fn() + ?Sized),
) {
    // Building must not compete with the desktop or the main thread. If this fails, the
    // normal priority does no harm.
    let _ = lower_priority(NICENESS);
    let mut memory = <(SectorBuilder, ColumnWriter)>::default();
    while let Some(job) = queue.next() {
        if results
            .send(build(job, &mut memory, world, storage))
            .is_err()
        {
            return;
        }
        notify();
    }
}
/// Builds a column. O(SECTOR_EDGE^2), and
/// [`ColumnBuilder::build`](crate::sector::ColumnBuilder::build) for each of its sectors.
fn build(
    job: Wanted,
    (builder, writer): &mut (SectorBuilder, ColumnWriter),
    world: &RwLock<World>,
    storage: &SectorStorage,
) -> Built {
    let source = ColumnSource::capture(&world.read().unwrap(), job.column);
    let (words, extent) = writer.write(builder.begin(source));
    Built {
        column: job.column,
        version: job.version,
        extent,
        allocation: storage.store(words),
    }
}

#[cfg(test)]
impl Workers {
    /// Does up to so many jobs right here.
    pub fn build(&self, jobs: usize, world: &RwLock<World>, storage: &SectorStorage) -> Vec<Built> {
        let mut memory = <(SectorBuilder, ColumnWriter)>::default();
        let next = || self.queue.state.lock().unwrap().pop();
        let built: Vec<_> = std::iter::from_fn(next)
            .take(jobs)
            .map(|job| build(job, &mut memory, world, storage))
            .collect();
        for built in &built {
            self.queue.finish(built);
        }
        built
    }
}
