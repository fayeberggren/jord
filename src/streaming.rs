//! Keeps nested boxes of voxels loaded around the camera.
//!
//! Level `n` is a cube of sectors whose voxels have an edge of 2^n base voxels.
//! Background workers build sectors; [`Streamer::update`] only moves and resizes
//! boxes, writes table entries, and publishes a new box once every sector in it is
//! ready, so a visible box never has holes.
//!
//! Each level's sector table is a torus of [`SLOTS`]^3 entries. The slots
//! outside the visible box are never read by the GPU, which makes them safe to
//! fill for the box's next position while frames are in flight.

use crate::{
    sector::{
        ColumnSource, SECTOR_EDGE, SectorBuilder, SectorColumn, SectorContent, root_slab,
        vertical_extent,
    },
    storage::{Allocation, SectorStorage},
    world::{MAXIMUM_EDIT_LEVEL, Voxel, VoxelCoordinate, World, low_bits},
};
use std::{
    any::Any,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, VecDeque},
    ptr::NonNull,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const LEVELS: usize = 12;
/// Table slots along each edge: one bit each in the `u64` masks of a [`Column`].
pub const SLOTS: i64 = 64;
pub const LEVEL_SLOTS: usize = (SLOTS * SLOTS * SLOTS) as usize;
/// Sectors along each edge of the smallest and largest visible boxes. The largest
/// leaves room in the torus for the sectors that enter when it moves.
pub const SPANS: std::ops::RangeInclusive<i64> = 20..=SLOTS - 4;
/// Sectors along each edge of the box a level starts with, which shows something of every
/// level early on.
const FIRST_SPAN: i64 = 12;
/// Sectors the camera may drift from a box's centre before the box follows.
const SLACK: f64 = 1.0;
/// Sectors along each edge of a [`Group`].
pub const GROUP: i64 = 4;
/// Groups along each edge of a level.
pub const GROUPS: usize = (SLOTS / GROUP) as usize;
/// How long to wait before asking for more memory again. The wait doubles each time
/// there is still none.
const MEMORY_RETRY: Duration = Duration::from_secs(5);
const LONGEST_MEMORY_RETRY: Duration = Duration::from_secs(320);
/// How often to look after a box that is loading.
const LOADING_CHECK: Duration = Duration::from_millis(10);

/// In sectors of a level, from the centre of the world.
pub type SectorPosition = [i64; 3];

/// A visible box in sector coordinates of its level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelBox {
    pub minimum: SectorPosition,
    /// Sectors along each edge.
    pub span: i64,
    /// Voxel rows above the bottom of `minimum` that hold everything solid.
    pub occupied: [u32; 2],
    /// Voxel rows above the bottom of `minimum` that hold no air at all.
    pub buried: u32,
}
impl LevelBox {
    fn new(minimum: SectorPosition, span: i64) -> Self {
        Self {
            minimum,
            span,
            occupied: [0; 2],
            buried: 0,
        }
    }
    /// Lowest sector of the group that contains the box's lowest sector.
    pub fn origin(&self) -> SectorPosition {
        self.minimum.map(|axis| axis & !(GROUP - 1))
    }
    fn contains(&self, position: SectorPosition) -> bool {
        (0..3).all(|i| (0..self.span).contains(&(position[i] - self.minimum[i])))
    }
    fn encloses(&self, other: &Self) -> bool {
        self.contains(other.minimum)
            && self.contains(other.minimum.map(|axis| axis + other.span - 1))
    }
    /// The rows of a column that are inside, as a mask of its torus.
    fn rows(&self, x: i64, z: i64) -> u64 {
        if self.contains([x, self.minimum[1], z]) {
            low_bits(self.span as i32).rotate_left(torus(self.minimum[1]) as u32)
        } else {
            0
        }
    }
    /// Whether the camera, in sectors, is at most `distance` from the centre.
    fn is_near(&self, camera: [f64; 3], distance: f64) -> bool {
        (0..3).all(|i| {
            (camera[i] - self.minimum[i] as f64 - self.span as f64 / 2.0).abs() <= distance
        })
    }
}

/// What [`GROUP`]^3 sectors contain: a bit for each that is not air, and for each that
/// has a tree. Bits are ordered y, x, z, fastest first, like in a tree node.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub occupied: u64,
    pub mixed: u64,
}
/// The groups of a visible box, counted from [`LevelBox::origin`] and ordered y, x, z.
pub type Groups = [Group; GROUPS * GROUPS * GROUPS];

/// New values, by index, of table entries that frames in flight may be reading.
pub type Patches = BTreeMap<u32, TableEntry>;

/// What rays need to know about a mixed sector before they look inside.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableEntry {
    /// Address on the GPU.
    pub tree: u64,
    /// The slab of the tree's root, as [`root_slab`] packs it.
    pub slab: u64,
}

/// Frames are counted from one; `completed` never exceeds `submitted`.
#[derive(Clone, Copy, Debug)]
pub struct FrameProgress {
    pub submitted: u64,
    pub completed: u64,
}

/// What should be loaded.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// In base voxels.
    pub camera: [f64; 3],
    /// How far terrain can be visible, in base voxels.
    pub reach: f64,
    /// Sectors along each edge of the boxes that keep voxels small on the screen.
    pub span: i64,
}

#[derive(Default)]
pub struct Update {
    /// Apply before the next frame reads the table.
    pub patches: Patches,
    /// Levels and positions of visible sectors that hold something else now.
    pub replaced: Vec<(usize, SectorPosition)>,
    /// Something visible changed.
    pub changed: bool,
}
impl Update {
    /// Adds what a later update returned.
    pub fn merge(&mut self, later: Self) {
        self.patches.extend(later.patches);
        self.replaced.extend(later.replaced);
        self.changed |= later.changed;
    }
}

/// The mapped sector table: [`LEVEL_SLOTS`] entries for each level.
pub struct SectorTable {
    entries: NonNull<TableEntry>,
    _owner: Arc<dyn Any + Send + Sync>,
}
// SAFETY: mapped memory has no thread affinity and is only written through
// `&mut Streamer`.
unsafe impl Send for SectorTable {}
impl SectorTable {
    pub const ENTRIES: usize = LEVELS * LEVEL_SLOTS;
    /// # Safety
    /// `entries` points to [`Self::ENTRIES`] entries that stay mapped while `owner`
    /// lives.
    pub unsafe fn new(entries: NonNull<TableEntry>, owner: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            entries,
            _owner: owner,
        }
    }
    fn write(&mut self, index: usize, entry: TableEntry) {
        assert!(index < Self::ENTRIES);
        // SAFETY: in bounds, and no frame in flight reads this slot.
        unsafe { self.entries.add(index).write_volatile(entry) };
    }
}

fn torus(axis: i64) -> usize {
    axis.rem_euclid(SLOTS) as usize
}
fn column_index(x: i64, z: i64) -> usize {
    torus(z) * SLOTS as usize + torus(x)
}
/// The set bits of a mask, lowest first.
fn bits(mut mask: u64) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        let bit = (mask != 0).then(|| mask.trailing_zeros());
        mask &= mask.wrapping_sub(1);
        bit
    })
}

/// The loaded sectors with one x and z. All are inside the level's visible or target
/// box, which share the torus, so a row stands for exactly one sector.
#[derive(Default)]
struct Column {
    /// A bit for each row of the torus.
    loaded: u64,
    occupied: u64,
    mixed: u64,
    trees: Vec<Tree>,
}
struct Tree {
    /// Row in the column's torus.
    row: u32,
    allocation: Allocation,
    slab: u64,
    /// Voxel rows of the sector that hold everything solid.
    occupied: [u32; 2],
}
impl Column {
    /// Takes a row's tree out. O(trees), of which a surface needs one or two.
    fn take_tree(&mut self, row: u32) -> Option<Allocation> {
        let index = self.trees.iter().position(|tree| tree.row == row)?;
        Some(self.trees.swap_remove(index).allocation)
    }
    /// Voxel rows of one occupied sector that hold everything solid.
    fn extent(&self, row: u32) -> [u32; 2] {
        (self.trees.iter().find(|tree| tree.row == row))
            .map_or([0, SECTOR_EDGE as u32], |tree| tree.occupied)
    }
}

struct Target {
    bounds: LevelBox,
    revision: u64,
    outstanding: usize,
    failed: bool,
}

struct Level {
    columns: Vec<Column>,
    visible: Option<LevelBox>,
    groups: Box<Groups>,
    /// Changes whenever `groups` does.
    version: u64,
    /// A visible sector changed since `groups` was computed.
    is_stale: bool,
    /// Slots outside `visible` may be written once this many frames completed.
    exclusive_after: u64,
    /// The memory of dropped sectors is free once this many frames completed.
    freed_after: u64,
    target: Option<Target>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    column: SectorColumn,
    /// Lowest sector and a bit for each sector above it that has to be built.
    bottom: i64,
    rows: u64,
    revision: u64,
    /// Whether this replaces sectors that an edit has changed.
    is_edit: bool,
    /// Boxes that only grow come last, then nearest sectors of the finest level first.
    priority: (bool, u32, i64),
}
impl Ord for Job {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (Reverse(self.priority), Reverse(self.revision))
            .cmp(&(Reverse(other.priority), Reverse(other.revision)))
    }
}
impl PartialOrd for Job {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

struct BuiltColumn {
    job: Job,
    /// Number of edits the sectors include.
    edits: u64,
    /// Rows counted like [`Job::rows`].
    occupied: u64,
    trees: Vec<Tree>,
    /// Rows that did not fit in memory.
    failed: u64,
}

struct Queue {
    jobs: Mutex<QueueState>,
    available: Condvar,
}
struct QueueState {
    pending: BinaryHeap<Job>,
    closed: bool,
}
impl Queue {
    /// Drops the jobs of a target that no worker has begun, and counts them.
    /// O(pending jobs).
    fn cancel(&self, revision: u64) -> usize {
        let mut queue = self.jobs.lock().unwrap();
        let before = queue.pending.len();
        queue.pending.retain(|job| job.revision != revision);
        before - queue.pending.len()
    }
}

/// The world and the number of edits made to it.
struct Edited {
    world: World,
    edits: u64,
}

pub struct Streamer {
    world: Arc<RwLock<Edited>>,
    storage: Arc<SectorStorage>,
    table: SectorTable,
    levels: Vec<Level>,
    queue: Arc<Queue>,
    results: Receiver<BuiltColumn>,
    workers: Vec<JoinHandle<()>>,
    revision: u64,
    /// Jobs submitted and not yet accepted or dropped.
    jobs: usize,
    /// Sectors that have to be rebuilt after edits.
    edited: BTreeSet<(usize, SectorPosition)>,
    /// Those that did not fit in memory. They look as before until there is room.
    postponed: BTreeSet<(usize, SectorPosition)>,
    /// Number of edits included in sectors that were rebuilt after edits, kept while
    /// jobs from before those edits may still finish.
    rebuilt: HashMap<(usize, SectorPosition), u64>,
    /// Allocations to free once the given number of frames has completed.
    retired: VecDeque<(u64, Allocation)>,
    /// Span asked for last, and the largest one to try in the memory there is.
    wanted_span: i64,
    span_limit: i64,
    /// When to try again after memory ran out, and how long to wait the next time.
    memory_retry: Option<Instant>,
    retry_delay: Duration,
    /// Whether a level should load something but cannot yet, for lack of memory or
    /// because frames in flight may still read what has to make room.
    is_starved: bool,
    is_blocked: bool,
}

impl Streamer {
    /// `notify` runs on a worker thread whenever a result is waiting.
    pub fn new(
        world: World,
        storage: SectorStorage,
        table: SectorTable,
        workers: usize,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let queue = Arc::new(Queue {
            jobs: Mutex::new(QueueState {
                pending: BinaryHeap::new(),
                closed: false,
            }),
            available: Condvar::new(),
        });
        let (sender, results) = mpsc::channel();
        let mut streamer = Self {
            world: Arc::new(RwLock::new(Edited { world, edits: 0 })),
            storage: Arc::new(storage),
            table,
            levels: (0..LEVELS)
                .map(|_| Level {
                    columns: (0..SLOTS * SLOTS).map(|_| Column::default()).collect(),
                    visible: None,
                    groups: Box::new([Group::default(); _]),
                    version: 0,
                    is_stale: false,
                    exclusive_after: 0,
                    freed_after: 0,
                    target: None,
                })
                .collect(),
            queue,
            results,
            workers: Vec::new(),
            revision: 0,
            jobs: 0,
            edited: BTreeSet::new(),
            postponed: BTreeSet::new(),
            rebuilt: HashMap::new(),
            retired: VecDeque::new(),
            wanted_span: 0,
            span_limit: *SPANS.end(),
            memory_retry: None,
            retry_delay: MEMORY_RETRY,
            is_starved: false,
            is_blocked: false,
        };
        let notify = Arc::new(notify);
        for index in 0..workers.max(1) {
            let queue = streamer.queue.clone();
            let world = streamer.world.clone();
            let storage = streamer.storage.clone();
            let (sender, notify) = (sender.clone(), notify.clone());
            streamer.workers.push(
                std::thread::Builder::new()
                    .name(format!("jord-world-{index}"))
                    .spawn(move || work(&queue, &world, &storage, &sender, &*notify))?,
            );
        }
        Ok(streamer)
    }

    pub fn visible(&self, level: usize) -> Option<LevelBox> {
        self.levels[level].visible
    }
    /// What the sectors of a visible box contain, and a number that changes with it.
    pub fn groups(&self, level: usize) -> (&Groups, u64) {
        (&self.levels[level].groups, self.levels[level].version)
    }
    /// Whether memory has kept boxes small and may be tried again.
    fn may_grow(&self) -> bool {
        self.span_limit < self.wanted_span && self.memory_retry.is_none()
    }
    /// Whether more will appear without a change of the view.
    pub fn is_loading(&self) -> bool {
        self.jobs > 0
            || !self.edited.is_empty()
            || self.is_blocked
            || self.may_grow()
            || self.levels.iter().any(|level| level.target.is_some())
    }
    /// How soon [`Self::update`] should run again even if the view stays the same;
    /// `None` when everything that should be visible is.
    pub fn next_update(&self) -> Option<Duration> {
        if self.is_loading() {
            return Some(LOADING_CHECK);
        }
        let is_short = self.is_starved || self.span_limit < self.wanted_span;
        (self.memory_retry)
            .filter(|_| is_short || !self.postponed.is_empty())
            .map(|retry| retry.saturating_duration_since(Instant::now()))
    }

    /// Changes one voxel; the affected sectors are rebuilt in the background.
    pub fn set_voxel(&mut self, p: VoxelCoordinate, value: Voxel) -> bool {
        let mut edited = self.world.write().unwrap();
        let changed = edited.world.set_voxel(p, value);
        if changed {
            edited.edits += 1;
            for level in 0..=MAXIMUM_EDIT_LEVEL {
                let shift = level + SECTOR_EDGE.trailing_zeros();
                self.edited
                    .insert((level as usize, [p.x, p.y, p.z].map(|axis| axis >> shift)));
            }
        }
        changed
    }

    /// Advances streaming without blocking.
    /// O(finished sectors + SLOTS^2 per level that changes).
    pub fn update(&mut self, view: View, frames: FrameProgress) -> Update {
        let mut update = Update::default();
        while self
            .retired
            .front()
            .is_some_and(|(frame, _)| *frame <= frames.completed)
        {
            let (_, allocation) = self.retired.pop_front().unwrap();
            self.storage.free(allocation);
        }
        while let Ok(built) = self.results.try_recv() {
            self.accept(built, frames, &mut update);
        }
        for level in self.levels.iter_mut().filter(|level| level.is_stale) {
            level.summarise();
        }
        self.rebuild_edited();
        if (self.memory_retry).is_some_and(|retry| retry <= Instant::now()) {
            self.memory_retry = None;
            self.edited.append(&mut self.postponed);
        }
        (self.is_starved, self.is_blocked) = (false, false);
        self.wanted_span = view.span;
        // Step by step, so that running out again costs little.
        if self.may_grow() && self.levels.iter().all(|level| level.target.is_none()) {
            self.span_limit += 2;
        }
        let wanted = view.span.min(self.span_limit);
        let mut is_covered = false;
        for index in 0..LEVELS {
            let scale = SECTOR_EDGE as f64 * f64::from(1u32 << index);
            // The coarsest level has to end behind the horizon.
            let least = if index + 1 == LEVELS {
                2 * (view.reach / scale + SLACK).ceil() as i64
            } else {
                0
            };
            let span = wanted.max(least).clamp(*SPANS.start(), *SPANS.end());
            // A level is needed when the finer boxes end before the horizon as they are now.
            let span = (!is_covered).then_some(span);
            let camera = view.camera.map(|axis| axis / scale);
            self.advance(index, camera, span, frames, &mut update);
            let span = (self.levels[index].visible).map_or(FIRST_SPAN, |visible| visible.span);
            is_covered |= (span as f64 / 2.0 - SLACK) * scale >= view.reach;
        }
        update
    }

    /// Publishes, abandons, or starts a level's next box. `span` is `None` when the
    /// level is not needed. O(1), and O(SLOTS^2) when one of these happens.
    fn advance(
        &mut self,
        index: usize,
        camera: [f64; 3],
        span: Option<i64>,
        frames: FrameProgress,
        update: &mut Update,
    ) {
        let level = &mut self.levels[index];
        // Whether the camera is still well inside a box.
        let is_useful = |bounds: &LevelBox| bounds.is_near(camera, bounds.span as f64 / 2.0 - 1.0);
        let mut is_smaller = false;
        // The box is useless once the camera has left it, and its slots are
        // needed elsewhere.
        if level.visible.is_some_and(|visible| !is_useful(&visible)) {
            level.visible = None;
            level.version += 1;
            is_smaller = true;
            // What it held is enough for its next box.
            self.memory_retry = self.memory_retry.map(|_| Instant::now());
        }
        if let Some(target) = level.target.take() {
            if !is_useful(&target.bounds) {
                self.jobs -= self.queue.cancel(target.revision);
                is_smaller = true;
            } else if target.outstanding > 0 {
                level.target = Some(target);
            } else {
                if !target.failed {
                    level.visible = Some(target.bounds);
                    if self.span_limit >= self.wanted_span {
                        self.retry_delay = MEMORY_RETRY;
                    }
                }
                is_smaller = true;
            }
        }
        if is_smaller {
            level.evict(frames.submitted, &mut self.retired);
            level.summarise();
            level.exclusive_after = level.exclusive_after.max(frames.submitted);
            level.freed_after = frames.submitted;
            update.changed = true;
        }
        let Some(mut span) = span else { return };
        if level.visible.is_none() {
            span = span.min(FIRST_SPAN);
        }
        if level.target.is_some() {
            return;
        }
        let mut allowed = [[i64::MIN, i64::MAX]; 3];
        if let Some(visible) = level.visible {
            // Small changes of the field of view are no reason to shrink.
            let has_memory = visible.span <= self.span_limit;
            if has_memory && span <= visible.span && span * 4 > visible.span * 3 {
                span = visible.span;
            }
            if span == visible.span && visible.is_near(camera, SLACK) {
                return;
            }
            // Old and new position must share the torus.
            allowed = (visible.minimum)
                .map(|minimum| [minimum + visible.span - SLOTS, minimum + SLOTS - span]);
        }
        let minimum = std::array::from_fn(|i| {
            let centred = (camera[i] - span as f64 / 2.0).round() as i64;
            centred.clamp(allowed[i][0], allowed[i][1])
        });
        let bounds = LevelBox::new(minimum, span);
        let needs_memory = !level
            .visible
            .is_some_and(|visible| visible.encloses(&bounds));
        if needs_memory && self.memory_retry.is_some() {
            self.is_starved = true;
            return;
        }
        if frames.completed < level.freed_after {
            self.is_blocked = true;
            return;
        }
        self.revision += 1;
        let revision = self.revision;
        let jobs = level.missing(index, bounds, camera, revision);
        level.target = Some(Target {
            bounds,
            revision,
            outstanding: jobs.len(),
            failed: false,
        });
        self.submit(jobs);
    }

    /// Leaves jobs to the workers. O(jobs * log pending jobs).
    fn submit(&mut self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        self.jobs += jobs.len();
        self.queue.jobs.lock().unwrap().pending.extend(jobs);
        self.queue.available.notify_all();
    }

    /// Stores the sectors of a finished job that are still wanted. O(sectors), and
    /// O(pending jobs) when memory has run out.
    fn accept(&mut self, built: BuiltColumn, frames: FrameProgress, update: &mut Update) {
        self.jobs -= 1;
        let (job, submitted) = (built.job, frames.submitted);
        let SectorColumn { level: index, x, z } = job.column;
        let index = index as usize;
        let level = &mut self.levels[index];
        let turn = torus(job.bottom) as u32;
        let visible = level.visible.map_or(0, |visible| visible.rows(x, z));
        let target = (level.target.as_ref()).map_or(0, |target| target.bounds.rows(x, z));
        let is_wanted = job.is_edit
            || (level.target.as_ref()).is_some_and(|target| target.revision == job.revision);
        let stored = if is_wanted {
            job.rows & !built.failed
        } else {
            0
        };
        let mut accepted = stored.rotate_left(turn) & (visible | target);
        if !self.rebuilt.is_empty() {
            for row in bits(stored) {
                let position = (index, [x, job.bottom + i64::from(row), z]);
                if (self.rebuilt.get(&position)).is_some_and(|edits| *edits > built.edits) {
                    accepted &= !(1u64 << row).rotate_left(turn);
                } else if job.is_edit {
                    self.rebuilt.insert(position, built.edits);
                }
            }
        }
        if self.jobs == 0 {
            self.rebuilt.clear();
        }

        let column = &mut level.columns[column_index(x, z)];
        for row in bits(accepted & column.mixed) {
            let allocation = column.take_tree(row).expect("mixed rows have trees");
            // Only rows of the visible box can have been read.
            self.retired.push_back((submitted, allocation));
        }
        // Frames in flight may read any slot of an older visible box.
        let is_shared = frames.completed < level.exclusive_after;
        let occupied = built.occupied.rotate_left(turn) & accepted;
        let mut mixed = 0;
        for tree in built.trees {
            let row = (tree.row + turn) % SLOTS as u32;
            if accepted >> row & 1 == 0 {
                self.storage.free(tree.allocation);
                continue;
            }
            mixed |= 1 << row;
            let slot = index * LEVEL_SLOTS + column_index(x, z) * SLOTS as usize + row as usize;
            let entry = TableEntry {
                tree: tree.allocation.address(),
                slab: tree.slab,
            };
            if is_shared || visible >> row & 1 == 1 {
                update.patches.insert(slot as u32, entry);
                // The next frame's patch must not overtake a later write.
                level.exclusive_after = submitted + 1;
            } else {
                self.table.write(slot, entry);
            }
            column.trees.push(Tree { row, ..tree });
        }
        column.loaded |= accepted;
        column.occupied = column.occupied & !accepted | occupied;
        column.mixed = column.mixed & !accepted | mixed;
        if accepted & visible != 0 {
            level.is_stale = true;
            update.changed = true;
            let rows = bits((accepted & visible).rotate_right(turn));
            (update.replaced).extend(rows.map(|row| (index, [x, job.bottom + i64::from(row), z])));
        }

        let has_failed = built.failed != 0;
        if let Some(target) = &mut level.target
            && target.revision == job.revision
        {
            target.outstanding -= 1;
            if has_failed {
                target.failed = true;
                let cancelled = self.queue.cancel(target.revision);
                target.outstanding -= cancelled;
                self.jobs -= cancelled;
                // The next box is as large as the one that fitted, or a quarter smaller.
                let span = target.bounds.span;
                let fitting = (level.visible.map(|visible| visible.span))
                    .filter(|visible| *visible < span)
                    .unwrap_or(span * 3 / 8 * 2);
                self.span_limit = self.span_limit.min(fitting).max(*SPANS.start());
            }
        }
        if !has_failed {
            return;
        }
        if job.is_edit {
            let rows = bits(built.failed);
            let positions = rows.map(|row| (index, [x, job.bottom + i64::from(row), z]));
            self.postponed.extend(positions);
        }
        if self.memory_retry.is_none() {
            eprintln!("Jord: graphics memory is full; distant terrain gets less detail");
            self.memory_retry = Some(Instant::now() + self.retry_delay);
            self.retry_delay = (self.retry_delay * 2).min(LONGEST_MEMORY_RETRY);
        }
    }

    /// Starts building the sectors that edits have changed again.
    /// O(changed sectors * log pending jobs).
    fn rebuild_edited(&mut self) {
        if self.edited.is_empty() {
            return;
        }
        self.revision += 1;
        let mut jobs = Vec::new();
        for (index, position) in std::mem::take(&mut self.edited) {
            let level = &self.levels[index];
            let target = level.target.as_ref().map(|target| target.bounds);
            if [level.visible, target]
                .iter()
                .flatten()
                .any(|bounds| bounds.contains(position))
            {
                self.rebuilt.entry((index, position)).or_default();
                jobs.push(Job {
                    column: SectorColumn {
                        level: index as u32,
                        x: position[0],
                        z: position[2],
                    },
                    bottom: position[1],
                    rows: 1,
                    revision: self.revision,
                    is_edit: true,
                    priority: (false, index as u32, -1),
                });
            }
        }
        self.submit(jobs);
    }
}
impl Level {
    /// Jobs for the sectors of a box that are not loaded. O(SLOTS^2).
    fn missing(&self, index: usize, bounds: LevelBox, camera: [f64; 3], revision: u64) -> Vec<Job> {
        let [x0, bottom, z0] = bounds.minimum;
        let is_growth = (self.visible).is_some_and(|visible| visible.span < bounds.span);
        let mut jobs = Vec::new();
        for z in z0..z0 + bounds.span {
            for x in x0..x0 + bounds.span {
                let missing = bounds.rows(x, z) & !self.columns[column_index(x, z)].loaded;
                if missing == 0 {
                    continue;
                }
                let offset = [x as f64 + 0.5 - camera[0], z as f64 + 0.5 - camera[2]];
                jobs.push(Job {
                    column: SectorColumn {
                        level: index as u32,
                        x,
                        z,
                    },
                    bottom,
                    rows: missing.rotate_right(torus(bottom) as u32),
                    revision,
                    is_edit: false,
                    priority: (
                        is_growth,
                        index as u32,
                        (offset[0] * offset[0] + offset[1] * offset[1]) as i64,
                    ),
                });
            }
        }
        jobs
    }

    /// Forgets the sectors outside the visible and target boxes. O(SLOTS^2).
    fn evict(&mut self, submitted: u64, retired: &mut VecDeque<(u64, Allocation)>) {
        let mut kept = vec![0u64; self.columns.len()];
        let target = self.target.as_ref().map(|target| target.bounds);
        for bounds in [self.visible, target].iter().flatten() {
            let [x0, _, z0] = bounds.minimum;
            for z in z0..z0 + bounds.span {
                for x in x0..x0 + bounds.span {
                    kept[column_index(x, z)] |= bounds.rows(x, z);
                }
            }
        }
        for (column, kept) in self.columns.iter_mut().zip(kept) {
            for row in bits(column.mixed & !kept) {
                let allocation = column.take_tree(row).expect("mixed rows have trees");
                retired.push_back((submitted, allocation));
            }
            column.loaded &= kept;
            column.occupied &= kept;
            column.mixed &= kept;
        }
    }

    /// Recomputes what the visible box's sectors add up to. O(SLOTS^2 GROUPS).
    fn summarise(&mut self) {
        self.is_stale = false;
        self.version += 1;
        self.groups.fill(Group::default());
        let Some(visible) = &mut self.visible else {
            return;
        };
        let origin = visible.origin();
        let [x0, y0, z0] = visible.minimum;
        let turn = torus(y0) as u32;
        let (mut lowest, mut highest, mut buried) = (u32::MAX, 0, visible.span as u32);
        for z in z0..z0 + visible.span {
            for x in x0..x0 + visible.span {
                let column = &self.columns[column_index(x, z)];
                let rows = visible.rows(x, z);
                // From here on bit 0 is the lowest row of the box.
                let occupied = (column.occupied & rows).rotate_right(turn);
                let mixed = (column.mixed & rows).rotate_right(turn);
                buried = buried.min((occupied & !mixed).trailing_ones());
                if occupied != 0 {
                    let [bottom, top] = [occupied.trailing_zeros(), occupied.ilog2()];
                    let extent = |row: u32| {
                        (column.extent((row + turn) % SLOTS as u32))
                            .map(|edge| row * SECTOR_EDGE as u32 + edge)
                    };
                    lowest = lowest.min(extent(bottom)[0]);
                    highest = highest.max(extent(top)[1]);
                }
                let [x, z] = [x - origin[0], z - origin[2]];
                let lift = y0 - origin[1];
                let first = ((z / GROUP) as usize * GROUPS + (x / GROUP) as usize) * GROUPS;
                let shift = GROUP * (x % GROUP) + GROUP * GROUP * (z % GROUP);
                for (y, group) in self.groups[first..first + GROUPS].iter_mut().enumerate() {
                    let nibble = |mask: u64| (mask << lift >> (GROUP as usize * y) & 15) << shift;
                    group.occupied |= nibble(occupied);
                    group.mixed |= nibble(mixed);
                }
            }
        }
        visible.occupied = [lowest.min(highest), highest];
        visible.buried = buried * SECTOR_EDGE as u32;
    }
}
impl Drop for Streamer {
    fn drop(&mut self) {
        self.queue.jobs.lock().unwrap().closed = true;
        self.queue.available.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn work(
    queue: &Queue,
    world: &RwLock<Edited>,
    storage: &SectorStorage,
    results: &Sender<BuiltColumn>,
    notify: &(impl Fn() + ?Sized),
) {
    yield_to_other_programs();
    let mut builder = SectorBuilder::default();
    loop {
        let job = {
            let mut state = queue.jobs.lock().unwrap();
            loop {
                if state.closed {
                    return;
                }
                match state.pending.pop() {
                    Some(job) => break job,
                    None => state = queue.available.wait(state).unwrap(),
                }
            }
        };
        let (source, edits) = {
            let edited = world.read().unwrap();
            let rows = job.bottom..job.bottom + i64::from(job.rows.ilog2() + 1);
            let source = ColumnSource::capture(&edited.world, job.column, rows);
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
        for row in bits(built.job.rows) {
            match sectors.build(built.job.bottom + i64::from(row)) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        sector::tree_voxel,
        storage::tests::{exhaust, host_storage, read},
    };

    const SPAN: i64 = 28;

    /// Index of a sector's table entry within its level.
    fn slot_index([x, y, z]: SectorPosition) -> usize {
        column_index(x, z) * SLOTS as usize + torus(y)
    }

    struct HostTable(Vec<TableEntry>);
    struct Fixture {
        streamer: Streamer,
        table: Arc<HostTable>,
        frames: FrameProgress,
        span: i64,
    }
    impl Fixture {
        fn new(world: World, blocks: usize) -> Self {
            let table = Arc::new(HostTable(vec![TableEntry::default(); SectorTable::ENTRIES]));
            let entries = NonNull::new(table.0.as_ptr().cast_mut()).unwrap();
            // SAFETY: the vector never moves and lives as long as its owner. Tests
            // only read it through volatile reads after the writes they expect.
            let shared = unsafe { SectorTable::new(entries, table.clone()) };
            let streamer = Streamer::new(world, host_storage(blocks), shared, 4, || {}).unwrap();
            Self {
                streamer,
                table,
                frames: FrameProgress {
                    submitted: 0,
                    completed: 0,
                },
                span: SPAN,
            }
        }
        /// Renders one frame with two more still in flight.
        fn frame(&mut self, camera: [f64; 3], reach: f64) -> Update {
            let view = View {
                camera,
                reach,
                span: self.span,
            };
            let update = self.streamer.update(view, self.frames);
            for (index, entry) in &update.patches {
                // SAFETY: single-threaded access to an entry of the live table.
                unsafe {
                    (self.table.0.as_ptr().cast_mut())
                        .add(*index as usize)
                        .write_volatile(*entry);
                }
            }
            self.frames.submitted += 1;
            self.frames.completed = self.frames.submitted.saturating_sub(2);
            update
        }
        fn settle(&mut self, camera: [f64; 3], reach: f64) {
            let start = Instant::now();
            loop {
                self.frame(camera, reach);
                if !self.streamer.is_loading() {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(120), "never settled");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        /// Looks a voxel up exactly like the shader: box, table, tree.
        fn voxel(&self, level: usize, voxel: [i64; 3]) -> Option<bool> {
            let sector = voxel.map(|axis| axis >> 8);
            let visible = self.streamer.visible(level)?;
            if !visible.contains(sector) {
                return None;
            }
            let row = (voxel[1] - visible.minimum[1] * 256) as u32;
            let local: [i64; 3] = std::array::from_fn(|i| sector[i] - visible.origin()[i]);
            let [x, y, z] = local.map(|axis| (axis / GROUP) as usize);
            let group = self.streamer.groups(level).0[(z * GROUPS + x) * GROUPS + y];
            let bit = local[1] % 4 + local[0] % 4 * 4 + local[2] % 4 * 16;
            let is_occupied = group.occupied >> bit & 1 == 1;
            let solid = if group.mixed >> bit & 1 == 1 {
                assert!(is_occupied);
                let slot = level * LEVEL_SLOTS + slot_index(sector);
                // SAFETY: in-bounds read of the live table.
                let entry = unsafe { self.table.0.as_ptr().add(slot).read_volatile() };
                let words = read(entry.tree, 60_000);
                tree_voxel(&words, voxel.map(|axis| (axis & 255) as usize))
            } else {
                is_occupied
            };
            assert!(!solid || (visible.occupied[0]..visible.occupied[1]).contains(&row));
            assert!(solid || row >= visible.buried);
            Some(solid)
        }
        fn assert_matches_world(&self, camera: [f64; 3]) {
            let world = &self.streamer.world.read().unwrap().world;
            for i in 0..400i64 {
                let x = camera[0] as i64 + (i * 7919) % 6000 - 3000;
                let z = camera[2] as i64 + (i * 104_729) % 6000 - 3000;
                let height = i64::from(crate::terrain::solid_top(
                    world.terrain().unwrap().height(x, z),
                    0,
                ));
                for y in [height - 1, height, camera[1] as i64 + (i % 41) * 100 - 2000] {
                    if let Some(solid) = self.voxel(0, [x, y, z]) {
                        let expected = world.voxel_at(VoxelCoordinate { x, y, z });
                        assert_eq!(solid, expected == Voxel::Solid, "({x}, {y}, {z})");
                    }
                }
            }
        }
    }

    fn ground(x: i64, z: i64) -> f64 {
        f64::from(World::default().terrain().unwrap().height(x, z))
    }

    #[test]
    fn a_moving_camera_always_sees_complete_correct_boxes() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [1536.0, ground(1536, -2560) + 32.0, -2560.0];
        fixture.settle(camera, 6000.0);
        fixture.assert_matches_world(camera);
        assert!(fixture.streamer.visible(1).is_some());
        let mut moves = 0;
        for step in 0..600 {
            let before = fixture.streamer.visible(0);
            // Let the workers catch up now and then, however busy the machine is.
            while step % 20 == 0 && fixture.streamer.levels[0].target.is_some() {
                fixture.frame(camera, 6000.0);
                std::thread::sleep(Duration::from_millis(1));
            }
            // Up to 11 voxels per frame: over a hundred times sprinting speed.
            camera[0] += 9.0;
            camera[2] -= 5.0;
            camera[1] += if step % 200 < 100 { 6.0 } else { -6.0 };
            fixture.frame(camera, 6000.0);
            moves += usize::from(fixture.streamer.visible(0) != before);
            if step % 60 == 0 {
                fixture.assert_matches_world(camera);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(moves > 10, "{moves}");
        fixture.settle(camera, 6000.0);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn slots_are_never_rewritten_while_a_frame_may_read_them() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        let mut in_flight: VecDeque<Option<(LevelBox, Vec<TableEntry>)>> = VecDeque::new();
        let snapshot = |fixture: &Fixture, visible: LevelBox| -> Vec<TableEntry> {
            let mut entries = Vec::new();
            for z in 0..visible.span {
                for x in 0..visible.span {
                    for y in 0..visible.span {
                        let position = [
                            visible.minimum[0] + x,
                            visible.minimum[1] + y,
                            visible.minimum[2] + z,
                        ];
                        // SAFETY: in-bounds read of the live table.
                        entries.push(unsafe {
                            fixture
                                .table
                                .0
                                .as_ptr()
                                .add(slot_index(position))
                                .read_volatile()
                        });
                    }
                }
            }
            entries
        };
        for step in 0..200 {
            camera[0] += 40.0;
            fixture.span = if step % 80 < 40 { 28 } else { 40 };
            fixture.frame(camera, 0.0);
            for (visible, entries) in in_flight.iter().flatten() {
                assert!(*entries == snapshot(&fixture, *visible));
            }
            let visible = fixture.streamer.visible(0);
            in_flight.push_back(visible.map(|visible| (visible, snapshot(&fixture, visible))));
            if in_flight.len() > 2 {
                in_flight.pop_front();
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn edits_appear_in_visible_boxes_and_free_their_old_sectors() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 6000.0);
        let top = ground(5, 5) as i64;
        for y in top + 20..top + 60 {
            for i in 0..16 {
                let voxel = VoxelCoordinate {
                    x: 5 + i % 4,
                    y,
                    z: 5 + i / 4,
                };
                assert!(fixture.streamer.set_voxel(voxel, Voxel::Solid));
            }
        }
        let start = Instant::now();
        while fixture.voxel(0, [5, top + 59, 5]) != Some(true)
            || fixture.voxel(1, [3, (top + 50) >> 1, 3]) != Some(true)
        {
            assert!(start.elapsed() < Duration::from_secs(20));
            fixture.frame(camera, 6000.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        for _ in 0..5 {
            fixture.frame(camera, 6000.0);
        }
        assert!(fixture.streamer.retired.is_empty());
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn a_teleport_recovers_and_full_memory_keeps_what_is_loaded() {
        let mut fixture = Fixture::new(World::default(), 16);
        fixture.settle([0.0, ground(0, 0), 0.0], 0.0);
        let far = [9.0e9, 4000.0, -3.0e9];
        fixture.settle(far, 0.0);
        fixture.assert_matches_world(far);

        let mut small = Fixture::new(World::default(), 0);
        for _ in 0..200 {
            small.frame([0.0, ground(0, 0), 0.0], 0.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(small.streamer.visible(0).is_none());
        assert!(small.streamer.memory_retry.is_some());
    }

    #[test]
    fn boxes_grow_and_shrink_with_the_wanted_span() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        let span = |fixture: &Fixture| fixture.streamer.visible(0).unwrap().span;
        let trees = |fixture: &Fixture| -> usize {
            let columns = &fixture.streamer.levels[0].columns;
            columns.iter().map(|column| column.trees.len()).sum()
        };
        fixture.settle(camera, 0.0);
        let before = trees(&fixture);
        fixture.span = 44;
        fixture.settle(camera, 0.0);
        assert_eq!(span(&fixture), 44);
        assert!(trees(&fixture) > before);
        fixture.assert_matches_world(camera);
        // A slightly smaller span changes nothing, a much smaller one frees memory.
        fixture.span = 40;
        fixture.settle(camera, 0.0);
        assert_eq!(span(&fixture), 44);
        fixture.span = SPAN;
        fixture.settle(camera, 0.0);
        assert_eq!(span(&fixture), SPAN);
        assert_eq!(trees(&fixture), before);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn edits_without_memory_wait_until_there_is_some() {
        let mut fixture = Fixture::new(World::default(), 2);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        let hoard = exhaust(&fixture.streamer.storage);
        let top = ground(5, 5) as i64;
        let voxel = VoxelCoordinate {
            x: 5,
            y: top + 20,
            z: 5,
        };
        assert!(fixture.streamer.set_voxel(voxel, Voxel::Solid));
        fixture.settle(camera, 0.0);
        assert!(!fixture.streamer.postponed.is_empty());
        assert!(fixture.streamer.next_update().unwrap() > LOADING_CHECK);
        assert_eq!(fixture.voxel(0, [5, top + 20, 5]), Some(false));

        for allocation in hoard {
            fixture.streamer.storage.free(allocation);
        }
        fixture.streamer.memory_retry = Some(Instant::now());
        fixture.settle(camera, 0.0);
        assert_eq!(fixture.voxel(0, [5, top + 20, 5]), Some(true));
        assert_eq!(fixture.streamer.next_update(), None);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn a_coarser_level_stands_in_until_the_finer_one_has_grown() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        // Level 0 reaches this far with its full box, but not with its first one.
        let reach = 12.0 * SECTOR_EDGE as f64;
        fixture.settle(camera, reach);
        assert_eq!(fixture.streamer.visible(0).unwrap().span, SPAN);
        assert!(fixture.streamer.visible(1).is_some());
        // The first box of level 2 reaches far enough.
        assert!(fixture.streamer.visible(3).is_none());
    }

    #[test]
    fn full_memory_costs_detail_instead_of_terrain() {
        let mut fixture = Fixture::new(World::default(), 2);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        // Two blocks hold boxes of 28 sectors, but not of 60.
        assert!(fixture.streamer.memory_retry.is_none());
        fixture.span = 60;
        let start = Instant::now();
        while fixture.streamer.memory_retry.is_none() {
            assert!(start.elapsed() < Duration::from_secs(120), "never ran out");
            fixture.frame(camera, 0.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(fixture.streamer.span_limit, SPAN);
        assert_eq!(fixture.streamer.visible(0).unwrap().span, SPAN);
        fixture.assert_matches_world(camera);

        // Later attempts find the largest box that fits.
        let start = Instant::now();
        while fixture.streamer.next_update() == Some(LOADING_CHECK)
            || fixture.streamer.span_limit == SPAN
        {
            if fixture.streamer.span_limit == SPAN {
                fixture.streamer.memory_retry = Some(Instant::now());
            }
            assert!(start.elapsed() < Duration::from_secs(120), "never settled");
            fixture.frame(camera, 0.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        let span = fixture.streamer.visible(0).unwrap().span;
        assert!(span > SPAN && span < 60, "{span}");
        assert_eq!(fixture.streamer.span_limit, span);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn boxes_follow_the_camera_while_voxels_change_every_frame() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        let before = fixture.streamer.visible(0).unwrap();
        camera[0] += 4.0 * SECTOR_EDGE as f64;
        let y = ground(5, 5) as i64 + 20;
        let start = Instant::now();
        for i in 0.. {
            let voxel = VoxelCoordinate { x: 5, y, z: 5 };
            let value = [Voxel::Solid, Voxel::Air][i % 2];
            assert!(fixture.streamer.set_voxel(voxel, value));
            fixture.frame(camera, 0.0);
            if fixture.streamer.visible(0) != Some(before) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "never moved");
            std::thread::sleep(Duration::from_millis(5));
        }
        fixture.settle(camera, 0.0);
        fixture.assert_matches_world(camera);
    }
}
