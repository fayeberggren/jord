//! Keeps nested boxes of voxels loaded around the camera.
//!
//! Level `n` is a cube of sectors whose voxels have an edge of 2^n base voxels.
//! [`workers`](crate::workers) build sectors; [`Streamer::update`] only moves and resizes
//! boxes, writes table entries, and publishes a new box once every sector in it is
//! ready, so a visible box never has holes.
//!
//! Each level's sector table is a torus of [`SLOTS`]^3 entries. The slots
//! outside the visible box are never read by the GPU, which makes them safe to
//! fill for the box's next position while frames are in flight.

use crate::{
    bits::{low_bits, set_bits},
    camera::Camera,
    sector::{SECTOR_EDGE, SectorColumn},
    storage::{Allocation, SectorStorage},
    terrain::{MAXIMUM_HEIGHT, MINIMUM_HEIGHT},
    torus::{self, SLOTS, slot},
    workers::{BuiltColumn, Edited, Job, Queue, Tree, work},
    world::{MAXIMUM_EDIT_LEVEL, PLANET_RADIUS, VOXEL_EDGE, Voxel, VoxelCoordinate, World},
};
use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    ptr::NonNull,
    sync::{
        Arc, RwLock,
        mpsc::{self, Receiver},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const LEVELS: usize = 12;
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
/// Largest edge of a voxel on the screen, in pixels at the image's centre, where a level
/// takes over from the next finer one. Such voxels are shaded as the full-size voxels
/// they stand for, so this only has to hide their outlines.
const LARGEST_COARSE_VOXEL: f64 = 0.45;

/// In sectors of a level, from the centre of the world.
pub type SectorPosition = [i64; 3];

/// A box in sector coordinates of its level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelBox {
    pub minimum: SectorPosition,
    /// Sectors along each edge.
    pub span: i64,
}
impl LevelBox {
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
            low_bits(self.span as u32).rotate_left(slot(self.minimum[1]) as u32)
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

/// What the sectors of a level's visible box add up to.
pub struct Contents {
    pub groups: Box<Groups>,
    /// Voxel rows above the bottom of the box that hold everything solid.
    pub occupied: [u32; 2],
    /// Voxel rows above the bottom of the box that hold no air at all.
    pub buried: u32,
    /// Changes whenever the rest does.
    pub version: u64,
}
impl Default for Contents {
    fn default() -> Self {
        Self {
            groups: Box::new([Group::default(); _]),
            occupied: [0; 2],
            buried: 0,
            version: 0,
        }
    }
}

/// New values, by index, of table entries that frames in flight may be reading.
pub type Patches = BTreeMap<u32, TableEntry>;

/// What rays need to know about a mixed sector before they look inside.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableEntry {
    /// Address on the GPU.
    pub tree: u64,
    /// The slab of the tree's root, as [`root_slab`](crate::sector::root_slab) packs it.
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
impl View {
    /// What a camera sees in an image of that many rows of pixels.
    pub fn new(camera: &Camera, image_height: u32) -> Self {
        let half_height = f64::from(camera.fov.to_radians() * 0.5).tan();
        // Pixels covered by something as large as it is far away.
        let focal = f64::from(image_height) * 0.5 / half_height;
        // Level n + 1 begins half a box, or span / 2 * SECTOR_EDGE voxels of level n, away
        // from the camera, and its voxels are twice as large as those.
        let span = 4.0 * focal / (LARGEST_COARSE_VOXEL * SECTOR_EDGE as f64);
        Self {
            camera: camera.position.map(|axis| axis / VOXEL_EDGE),
            reach: reach(camera.position[1]) / VOXEL_EDGE,
            span: ((span / 2.0).ceil() as i64 * 2).clamp(*SPANS.start(), *SPANS.end()),
        }
    }
}

/// How far terrain can be visible from a height above sea level, in metres: the
/// line of sight that grazes the lowest ground and still meets the highest.
fn reach(height: f64) -> f64 {
    let floor = PLANET_RADIUS + f64::from(MINIMUM_HEIGHT) * VOXEL_EDGE;
    let to_horizon = |height: f64| (floor / (PLANET_RADIUS + height).max(floor)).acos();
    PLANET_RADIUS * (to_horizon(height) + to_horizon(f64::from(MAXIMUM_HEIGHT) * VOXEL_EDGE))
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

fn column_index(x: i64, z: i64) -> usize {
    slot(z) * SLOTS as usize + slot(x)
}

/// The loaded sectors with one x and z. All are inside the level's visible or target
/// box, which share the torus, so a row stands for exactly one sector.
#[derive(Default)]
struct Column {
    /// A bit for each row of the torus.
    loaded: u64,
    occupied: u64,
    trees: Vec<Tree>,
}
impl Column {
    /// The rows that have a tree. O(trees), of which a surface needs one or two.
    fn mixed(&self) -> u64 {
        self.trees.iter().fold(0, |rows, tree| rows | 1 << tree.row)
    }
    /// Takes the trees in a mask of rows out. O(trees).
    fn take_trees(&mut self, rows: u64) -> impl Iterator<Item = Allocation> {
        (self
            .trees
            .extract_if(.., move |tree| rows >> tree.row & 1 == 1))
        .map(|tree| tree.allocation)
    }
    /// Voxel rows of one occupied sector that hold everything solid. O(trees).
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
    /// Of `visible`.
    contents: Contents,
    /// A visible sector changed since `contents` was computed.
    is_stale: bool,
    /// Slots outside `visible` may be written once this many frames completed.
    exclusive_after: u64,
    /// The memory of dropped sectors is free once this many frames completed.
    freed_after: u64,
    target: Option<Target>,
    /// Span of the last box that did not fit in memory. Others at least as wide wait until
    /// more memory is asked for.
    too_wide: Option<i64>,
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
    /// Those with a job. Further edits wait for it, so that a sector which changes all
    /// the time never takes more than one worker.
    rebuilding: BTreeSet<(usize, SectorPosition)>,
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
        let (sender, results) = mpsc::channel();
        let mut streamer = Self {
            world: Arc::new(RwLock::new(Edited { world, edits: 0 })),
            storage: Arc::new(storage),
            table,
            levels: (0..LEVELS)
                .map(|_| Level {
                    columns: (0..SLOTS * SLOTS).map(|_| Column::default()).collect(),
                    visible: None,
                    contents: Contents::default(),
                    is_stale: false,
                    exclusive_after: 0,
                    freed_after: 0,
                    target: None,
                    too_wide: None,
                })
                .collect(),
            queue: Arc::new(Queue::default()),
            results,
            workers: Vec::new(),
            revision: 0,
            jobs: 0,
            edited: BTreeSet::new(),
            rebuilding: BTreeSet::new(),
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
    pub fn contents(&self, level: usize) -> &Contents {
        &self.levels[level].contents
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
    /// O(finished, freed, and edited sectors * log jobs), and
    /// O(SLOTS^2 * GROUPS + pending jobs) for each level that changes.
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
            for level in &mut self.levels {
                level.too_wide = None;
            }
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
            let camera = view.camera.map(|axis| axis / scale);
            self.finish_boxes(index, camera, frames, &mut update);
            // A level is needed when the finer boxes end before the horizon as they are now.
            if !is_covered {
                self.start_box(index, camera, span, frames);
            }
            let span = (self.levels[index].visible).map_or(FIRST_SPAN, |visible| visible.span);
            is_covered |= (span as f64 / 2.0 - SLACK) * scale >= view.reach;
        }
        update
    }

    /// Drops a level's boxes that the camera has left, and publishes its next one once
    /// that is complete. O(1), and O(SLOTS^2 * GROUPS + pending jobs) when one of these
    /// happens.
    fn finish_boxes(
        &mut self,
        index: usize,
        camera: [f64; 3],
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
            is_smaller = true;
            // What it held is enough for its next box.
            level.too_wide = None;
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
    }

    /// Starts loading a level's next box, of about `span` sectors along each edge, if the
    /// camera or the span calls for one and there is room.
    /// O(1), and O(SLOTS^2 * log pending jobs) if so.
    fn start_box(&mut self, index: usize, camera: [f64; 3], mut span: i64, frames: FrameProgress) {
        let level = &mut self.levels[index];
        if level.target.is_some() {
            return;
        }
        if level.visible.is_none() {
            span = span.min(FIRST_SPAN);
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
        let bounds = LevelBox { minimum, span };
        let needs_memory = !level
            .visible
            .is_some_and(|visible| visible.encloses(&bounds));
        if needs_memory && level.too_wide.is_some_and(|failed| failed <= span) {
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
        self.jobs += jobs.len();
        self.queue.submit(jobs);
    }

    /// Stores the sectors of a finished job that are still wanted. O(sectors), and
    /// O(pending jobs) when memory has run out.
    fn accept(&mut self, built: BuiltColumn, frames: FrameProgress, update: &mut Update) {
        self.jobs -= 1;
        let (job, submitted) = (built.job, frames.submitted);
        let SectorColumn { level: index, x, z } = job.column;
        let index = index as usize;
        let level = &mut self.levels[index];
        let position = |row| (index, [x, torus::sector(job.bottom, row), z]);
        let visible = level.visible.map_or(0, |visible| visible.rows(x, z));
        let target = (level.target.as_ref()).map_or(0, |target| target.bounds.rows(x, z));
        let is_wanted = job.is_edit
            || (level.target.as_ref()).is_some_and(|target| target.revision == job.revision);
        let stored = if is_wanted {
            job.rows & !built.failed
        } else {
            0
        };
        let mut accepted = stored & (visible | target);
        for row in set_bits(stored) {
            let position = position(row);
            if (self.rebuilt.get(&position)).is_some_and(|edits| *edits > built.edits) {
                accepted &= !(1 << row);
            } else if job.is_edit {
                self.rebuilt.insert(position, built.edits);
            }
        }
        if self.jobs == 0 {
            self.rebuilt.clear();
        }

        let column = &mut level.columns[column_index(x, z)];
        let replaced = column.take_trees(accepted);
        (self.retired).extend(replaced.map(|allocation| (submitted, allocation)));
        // Frames in flight may read any slot of an older visible box.
        let is_shared = frames.completed < level.exclusive_after;
        for tree in built.trees {
            let row = tree.row;
            if accepted >> row & 1 == 0 {
                self.storage.free(tree.allocation);
                continue;
            }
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
            column.trees.push(tree);
        }
        column.loaded |= accepted;
        column.occupied = column.occupied & !accepted | built.occupied & accepted;

        if accepted & visible != 0 {
            level.is_stale = true;
            update.changed = true;
            (update.replaced).extend(set_bits(accepted & visible).map(position));
        }

        if let Some(target) = &mut level.target
            && target.revision == job.revision
        {
            target.outstanding -= 1;
        }
        if job.is_edit {
            for row in set_bits(job.rows) {
                self.rebuilding.remove(&position(row));
            }
            (self.postponed).extend(set_bits(built.failed).map(position));
        }
        if built.failed != 0 {
            self.run_out_of_memory(index, job.revision);
        }
    }

    /// Gives up a level's next box if that is what a job without room was for, and waits
    /// before more memory is asked for. O(pending jobs).
    fn run_out_of_memory(&mut self, index: usize, revision: u64) {
        let level = &mut self.levels[index];
        if let Some(target) = &mut level.target
            && target.revision == revision
        {
            target.failed = true;
            let cancelled = self.queue.cancel(revision);
            target.outstanding -= cancelled;
            self.jobs -= cancelled;
            let span = target.bounds.span;
            level.too_wide = Some(span);
            // The next box is as large as the one that fitted, or a quarter smaller.
            let fitting = (level.visible.map(|visible| visible.span))
                .filter(|visible| *visible < span)
                .unwrap_or(span * 3 / 8 * 2);
            self.span_limit = self.span_limit.min(fitting).max(*SPANS.start());
        }
        if self.memory_retry.is_none() {
            eprintln!("Jord: graphics memory is full; distant terrain gets less detail");
            self.memory_retry = Some(Instant::now() + self.retry_delay);
            self.retry_delay = (self.retry_delay * 2).min(LONGEST_MEMORY_RETRY);
        }
    }

    /// Starts building the sectors that edits have changed again.
    /// O(changed sectors * log(sectors being rebuilt + pending jobs)).
    fn rebuild_edited(&mut self) {
        if self.edited.is_empty() {
            return;
        }
        self.revision += 1;
        let mut jobs = Vec::new();
        let (waiting, idle) = (std::mem::take(&mut self.edited).into_iter())
            .partition(|sector| self.rebuilding.contains(sector));
        self.edited = waiting;
        for (index, position) in idle {
            let level = &self.levels[index];
            let target = level.target.as_ref().map(|target| target.bounds);
            if [level.visible, target]
                .iter()
                .flatten()
                .any(|bounds| bounds.contains(position))
            {
                self.rebuilding.insert((index, position));
                jobs.push(Job {
                    priority: (false, index as u32, -1),
                    revision: self.revision,
                    column: SectorColumn {
                        level: index as u32,
                        x: position[0],
                        z: position[2],
                    },
                    bottom: position[1],
                    rows: 1 << slot(position[1]),
                    is_edit: true,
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
                let rows = bounds.rows(x, z) & !self.columns[column_index(x, z)].loaded;
                if rows == 0 {
                    continue;
                }
                let offset = [x as f64 + 0.5 - camera[0], z as f64 + 0.5 - camera[2]];
                jobs.push(Job {
                    priority: (
                        is_growth,
                        index as u32,
                        (offset[0] * offset[0] + offset[1] * offset[1]) as i64,
                    ),
                    revision,
                    column: SectorColumn {
                        level: index as u32,
                        x,
                        z,
                    },
                    bottom,
                    rows,
                    is_edit: false,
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
            let dropped = column.take_trees(!kept);
            retired.extend(dropped.map(|allocation| (submitted, allocation)));
            column.loaded &= kept;
            column.occupied &= kept;
        }
    }

    /// Recomputes what the visible box's sectors add up to. O(SLOTS^2 * GROUPS).
    fn summarise(&mut self) {
        self.is_stale = false;
        let contents = &mut self.contents;
        contents.version += 1;
        contents.groups.fill(Group::default());
        (contents.occupied, contents.buried) = ([0; 2], 0);
        let Some(visible) = &self.visible else {
            return;
        };
        let origin = visible.origin();
        let [x0, y0, z0] = visible.minimum;
        let turn = slot(y0) as u32;
        let (mut lowest, mut highest, mut buried) = (u32::MAX, 0, visible.span as u32);
        for z in z0..z0 + visible.span {
            for x in x0..x0 + visible.span {
                let column = &self.columns[column_index(x, z)];
                let rows = visible.rows(x, z);
                // From here on bit 0 is the lowest row of the box.
                let occupied = (column.occupied & rows).rotate_right(turn);
                let mixed = (column.mixed() & rows).rotate_right(turn);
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
                for (y, group) in contents.groups[first..first + GROUPS]
                    .iter_mut()
                    .enumerate()
                {
                    let nibble = |mask: u64| (mask << lift >> (GROUP as usize * y) & 15) << shift;
                    group.occupied |= nibble(occupied);
                    group.mixed |= nibble(mixed);
                }
            }
        }
        contents.occupied = [lowest.min(highest), highest];
        contents.buried = buried * SECTOR_EDGE as u32;
    }
}
impl Drop for Streamer {
    fn drop(&mut self) {
        self.queue.close();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        glsl::{self, fields},
        sector::{SectorContent, tree_voxel},
        storage::tests::{exhaust, host_storage, read},
    };

    const SPAN: i64 = 28;
    /// After which something waits for what never comes, however busy the computer is.
    const PATIENCE: Duration = Duration::from_secs(120);

    /// Index of a sector's table entry within its level.
    fn slot_index([x, y, z]: SectorPosition) -> usize {
        column_index(x, z) * SLOTS as usize + slot(y)
    }

    struct HostTable(Vec<TableEntry>);
    /// A frame that the graphics card has yet to draw. It may get to it at any time until the
    /// frame counts as completed.
    struct Frame {
        patches: Patches,
        /// Index, entry, and root of every visible tree.
        trees: Vec<(usize, TableEntry, [u64; 4])>,
    }
    struct Fixture {
        streamer: Streamer,
        table: Arc<HostTable>,
        /// What has changed since the last frame.
        update: Update,
        in_flight: VecDeque<Frame>,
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
                update: Update::default(),
                in_flight: VecDeque::new(),
                frames: FrameProgress {
                    submitted: 0,
                    completed: 0,
                },
                span: SPAN,
            }
        }
        /// Submits one frame, with one more still in flight.
        fn frame(&mut self, camera: [f64; 3], reach: f64) {
            let view = View {
                camera,
                reach,
                span: self.span,
            };
            (self.update).merge(self.streamer.update(view, self.frames));
            self.in_flight.push_back(Frame {
                patches: std::mem::take(&mut self.update).patches,
                trees: self.visible_trees(),
            });
            self.frames.submitted += 1;
            if self.in_flight.len() > 2 {
                self.complete_frame();
            }
        }
        /// Draws the oldest frame as late as possible, and checks that it still finds what was
        /// there when it was submitted.
        fn complete_frame(&mut self) {
            let frame = self.in_flight.pop_front().unwrap();
            for (index, entry) in &frame.patches {
                // SAFETY: single-threaded access to an entry of the live table.
                unsafe {
                    (self.table.0.as_ptr().cast_mut())
                        .add(*index as usize)
                        .write_volatile(*entry);
                }
            }
            for (index, entry, root) in &frame.trees {
                assert_eq!(self.table_entry(*index), *entry, "entry {index}");
                assert_eq!(read(entry.tree, 4), root, "tree {index}");
            }
            self.frames.completed += 1;
        }
        fn table_entry(&self, index: usize) -> TableEntry {
            // SAFETY: a read of the live table, inside its bounds.
            unsafe { (&raw const self.table.0[index]).read_volatile() }
        }
        /// The trees in all visible boxes, each of which has to be complete.
        fn visible_trees(&self) -> Vec<(usize, TableEntry, [u64; 4])> {
            let mut trees = Vec::new();
            for (index, level) in self.streamer.levels.iter().enumerate() {
                let Some(visible) = level.visible else {
                    continue;
                };
                for (i, column) in level.columns.iter().enumerate() {
                    let [x, z] = [i as i64 % SLOTS, i as i64 / SLOTS];
                    let [x, z] = [(0, x), (2, z)]
                        .map(|(axis, slot)| torus::sector(visible.minimum[axis], slot as u32));
                    let rows = visible.rows(x, z);
                    assert_eq!(column.loaded & rows, rows);
                    for tree in column.trees.iter().filter(|tree| rows >> tree.row & 1 == 1) {
                        let place = (index * LEVEL_SLOTS + i * SLOTS as usize) + tree.row as usize;
                        let entry = TableEntry {
                            tree: tree.allocation.address(),
                            slab: tree.slab,
                        };
                        trees.push((place, entry, read(entry.tree, 4).try_into().unwrap()));
                    }
                }
            }
            trees
        }
        /// Hands in a finished job for one sector of level 0: one after an edit, or one for the
        /// target with revision 1.
        fn finish(
            &mut self,
            [x, y, z]: SectorPosition,
            is_edit: bool,
            edits: u64,
            content: SectorContent,
        ) {
            let row = slot(y) as u32;
            let job = Job {
                priority: Default::default(),
                revision: if is_edit { 0 } else { 1 },
                column: SectorColumn { level: 0, x, z },
                bottom: y,
                rows: 1 << row,
                is_edit,
            };
            let tree = match content {
                SectorContent::Tree(words) => Some(Tree {
                    row,
                    allocation: self.streamer.storage.store(words).unwrap(),
                    slab: 0,
                    occupied: [0, SECTOR_EDGE as u32],
                }),
                _ => None,
            };
            let built = BuiltColumn {
                occupied: u64::from(content != SectorContent::Air) << row,
                trees: tree.into_iter().collect(),
                failed: 0,
                edits,
                job,
            };
            self.streamer.jobs += 1;
            (self.streamer).accept(built, self.frames, &mut self.update);
        }
        /// Submits frames until something has happened.
        fn wait(&mut self, camera: [f64; 3], reach: f64, is_done: impl Fn(&Self) -> bool) {
            let start = Instant::now();
            while !is_done(self) {
                assert!(start.elapsed() < PATIENCE, "waited in vain");
                self.frame(camera, reach);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        /// Waits until everything is loaded and every frame drawn.
        fn settle(&mut self, camera: [f64; 3], reach: f64) {
            self.frame(camera, reach);
            self.wait(camera, reach, |fixture| !fixture.streamer.is_loading());
            while !self.in_flight.is_empty() {
                self.complete_frame();
            }
        }
        /// Looks a voxel up exactly like the last frame's shaders: box, table, tree.
        fn voxel(&self, level: usize, voxel: [i64; 3]) -> Option<bool> {
            let sector = voxel.map(|axis| axis >> 8);
            let visible = self.streamer.visible(level)?;
            if !visible.contains(sector) {
                return None;
            }
            let row = (voxel[1] - visible.minimum[1] * 256) as u32;
            let local: [i64; 3] = std::array::from_fn(|i| sector[i] - visible.origin()[i]);
            let [x, y, z] = local.map(|axis| (axis / GROUP) as usize);
            let contents = self.streamer.contents(level);
            let group = contents.groups[(z * GROUPS + x) * GROUPS + y];
            let bit = local[1] % 4 + local[0] % 4 * 4 + local[2] % 4 * 16;
            let is_occupied = group.occupied >> bit & 1 == 1;
            let solid = if group.mixed >> bit & 1 == 1 {
                assert!(is_occupied);
                let index = level * LEVEL_SLOTS + slot_index(sector);
                let mut patches = self.in_flight.iter().rev().map(|frame| &frame.patches);
                let entry = (patches
                    .find_map(|patches| patches.get(&(index as u32)))
                    .copied())
                .unwrap_or_else(|| self.table_entry(index));
                let words = read(entry.tree, 60_000);
                tree_voxel(words, voxel.map(|axis| (axis & 255) as usize))
            } else {
                is_occupied
            };
            assert!(!solid || (contents.occupied[0]..contents.occupied[1]).contains(&row));
            assert!(solid || row >= contents.buried);
            Some(solid)
        }
        fn assert_matches_world(&self, camera: [f64; 3]) {
            let world = &self.streamer.world.read().unwrap().world;
            for i in 0..400i64 {
                let x = camera[0] as i64 + (i * 7919) % 6000 - 3000;
                let z = camera[2] as i64 + (i * 104_729) % 6000 - 3000;
                let height = i64::from(crate::terrain::solid_top(world.terrain().height(x, z), 0));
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
        f64::from(World::default().terrain().height(x, z))
    }

    #[test]
    fn the_table_and_groups_match_the_shaders() {
        glsl::assert_constants(&[
            ("level_count", LEVELS as f64),
            ("slots", SLOTS as f64),
            ("groups", GROUPS as f64),
        ]);
        let group = fields!(Group: occupied, mixed);
        assert_eq!(glsl::layout("Contents"), (group, size_of::<Group>()));
        let entry = fields!(TableEntry: tree, slab);
        let (mut fields, size) = glsl::layout("Sector");
        // Shaders read the slab's word in two halves, of which the lower one is the cone.
        fields.remove(2);
        fields[1].name = "slab".to_owned();
        fields[1].element = "u64";
        assert_eq!((fields, size), (entry, size_of::<TableEntry>()));
    }

    #[test]
    fn reach_grows_with_height_and_stays_finite_underground() {
        let sea_level = reach(0.0);
        assert!((150_000.0..160_000.0).contains(&sea_level), "{sea_level}");
        assert!(reach(500.0) > sea_level);
        assert!(reach(-10_000.0) > 90_000.0);
        // Every level together reaches the horizon from any mountain.
        let covered = *SPANS.start() as f64 / 2.0 * SECTOR_EDGE as f64 * VOXEL_EDGE * 2048.0;
        assert!(covered > reach(2_000.0));
    }

    #[test]
    fn boxes_are_as_wide_as_the_pixels_call_for() {
        let mut camera = Camera::new(10.0, 0.0);
        let span = |camera: &Camera, lines| View::new(camera, lines).span;
        let documented = [
            (100, 20),
            (1055, 20),
            (1080, 22),
            (1440, 28),
            (2160, 42),
            (3062, 60),
            (9000, 60),
        ];
        for (lines, expected) in documented {
            assert_eq!(span(&camera, lines), expected, "{lines} lines");
        }
        camera.fov = 90.0;
        assert_eq!(span(&camera, 1440), 26);
        let position = View::new(&camera, 1440).camera;
        assert_eq!(position, camera.position.map(|axis| axis * 16.0));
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
            if step % 20 == 0 {
                let is_idle = |fixture: &Fixture| fixture.streamer.levels[0].target.is_none();
                fixture.wait(camera, 6000.0, is_idle);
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

    /// The checks are those of every [`Frame`].
    #[test]
    fn frames_in_flight_see_no_change_while_boxes_move_and_resize() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        for change in 0..10 {
            fixture.span = [28, 40][change % 2];
            let before = fixture.streamer.visible(0).unwrap();
            camera[0] += 3.0 * SECTOR_EDGE as f64;
            fixture.wait(camera, 0.0, |fixture| {
                fixture.streamer.visible(0) != Some(before)
            });
        }
    }

    #[test]
    fn an_edited_sector_stays_right_while_it_goes_from_one_box_to_the_next() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        let row = fixture.streamer.levels[0].columns[column_index(0, 0)].trees[0].row;
        let bottom = fixture.streamer.visible(0).unwrap().minimum[1];
        let sector = [0, torus::sector(bottom, row), 0];
        let mut version = 0;
        let mut edit = |fixture: &mut Fixture| {
            version += 1;
            fixture.finish(sector, true, version, SectorContent::Tree(&[version; 4]));
        };

        // The next box lacks nothing but one job that never ends.
        camera[0] += 3.0 * SECTOR_EDGE as f64;
        fixture.frame(camera, 0.0);
        let target = |fixture: &mut Fixture| fixture.streamer.levels[0].target.take();
        let mut next = target(&mut fixture).unwrap();
        next.outstanding += 1;
        fixture.streamer.levels[0].target = Some(next);
        fixture.wait(camera, 0.0, |fixture| {
            let target = fixture.streamer.levels[0].target.as_ref();
            target.unwrap().outstanding == 1
        });
        for _ in 0..3 {
            edit(&mut fixture);
            fixture.frame(camera, 0.0);
        }
        // The camera leaves the visible box, but not the next one.
        camera[0] += 12.5 * SECTOR_EDGE as f64;
        for _ in 0..3 {
            edit(&mut fixture);
            fixture.frame(camera, 0.0);
            assert_eq!(fixture.streamer.visible(0), None);
        }
        let mut next = target(&mut fixture).unwrap();
        next.outstanding -= 1;
        fixture.streamer.levels[0].target = Some(next);
        for _ in 0..5 {
            fixture.frame(camera, 0.0);
            assert!(fixture.streamer.visible(0).is_some());
        }
    }

    #[test]
    fn a_box_waits_for_the_memory_that_the_last_one_dropped() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        let before = fixture.streamer.visible(0);
        camera[0] += 3.0 * SECTOR_EDGE as f64;
        fixture.wait(camera, 0.0, |fixture| fixture.streamer.visible(0) != before);
        // The older one of the two frames in flight may read what has just been dropped.
        camera[0] += 3.0 * SECTOR_EDGE as f64;
        fixture.frame(camera, 0.0);
        assert!(fixture.streamer.levels[0].target.is_none());
        assert!(fixture.streamer.is_loading());
        fixture.frame(camera, 0.0);
        assert!(fixture.streamer.levels[0].target.is_some());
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
        fixture.wait(camera, 6000.0, |fixture| {
            fixture.voxel(0, [5, top + 59, 5]) == Some(true)
                && fixture.voxel(1, [3, (top + 50) >> 1, 3]) == Some(true)
        });
        fixture.settle(camera, 6000.0);
        fixture.frame(camera, 6000.0);
        assert!(fixture.streamer.retired.is_empty());
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn a_sector_has_one_rebuild_at_a_time() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        // Without workers, jobs stay where they are.
        fixture.streamer.queue.close();
        let y = ground(5, 5) as i64 + 20;
        let voxel = VoxelCoordinate { x: 5, y, z: 5 };
        fixture.streamer.set_voxel(voxel, Voxel::Solid);
        fixture.frame(camera, 0.0);
        assert_eq!(fixture.streamer.jobs, 1);
        fixture.streamer.set_voxel(voxel, Voxel::Air);
        fixture.frame(camera, 0.0);
        assert_eq!(fixture.streamer.jobs, 1);

        let sector = fixture.streamer.rebuilding.first().unwrap().1;
        fixture.finish(sector, true, 1, SectorContent::Solid);
        fixture.streamer.jobs -= 1;
        assert_eq!(fixture.streamer.jobs, 0);
        fixture.frame(camera, 0.0);
        assert_eq!(fixture.streamer.jobs, 1);
    }

    #[test]
    fn a_sector_never_goes_back_to_before_an_edit() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        let bounds = fixture.streamer.visible(0).unwrap();
        let [x, y, z] = bounds.minimum;
        let is_solid = |fixture: &Fixture| {
            let column = &fixture.streamer.levels[0].columns[column_index(x, z)];
            column.occupied >> slot(y) & 1 == 1
        };
        assert!(is_solid(&fixture));
        fixture.streamer.levels[0].target = Some(Target {
            bounds,
            revision: 1,
            outstanding: 3,
            failed: false,
        });
        // Another one is still to come.
        fixture.streamer.jobs = 1;
        fixture.finish(bounds.minimum, true, 2, SectorContent::Air);
        assert!(!is_solid(&fixture));
        fixture.finish(bounds.minimum, false, 1, SectorContent::Solid);
        assert!(!is_solid(&fixture));
        fixture.finish(bounds.minimum, false, 2, SectorContent::Solid);
        assert!(is_solid(&fixture));
    }

    #[test]
    fn a_teleport_loads_the_new_place() {
        let mut fixture = Fixture::new(World::default(), 16);
        fixture.settle([0.0, ground(0, 0), 0.0], 0.0);
        let far = [9.0e9, 4000.0, -3.0e9];
        fixture.settle(far, 0.0);
        fixture.assert_matches_world(far);
    }

    #[test]
    fn a_box_that_never_fitted_in_memory_stays_invisible() {
        let mut fixture = Fixture::new(World::default(), 0);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        assert!(fixture.streamer.visible(0).is_none());
        assert!(fixture.streamer.memory_retry.is_some());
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
        fixture.wait(camera, 0.0, |fixture| {
            fixture.streamer.memory_retry.is_some()
        });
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
            assert!(start.elapsed() < PATIENCE, "never settled");
            fixture.frame(camera, 0.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        let span = fixture.streamer.visible(0).unwrap().span;
        assert!(span > SPAN && span < 60, "{span}");
        assert_eq!(fixture.streamer.span_limit, span);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn boxes_follow_the_camera_while_memory_is_full() {
        let mut fixture = Fixture::new(World::default(), 2);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        fixture.streamer.retry_delay = LONGEST_MEMORY_RETRY;
        // More than fits in two blocks.
        fixture.span = 60;
        fixture.settle(camera, 0.0);
        for _ in 0..12 {
            camera[0] += 1.5 * SECTOR_EDGE as f64;
            fixture.settle(camera, 0.0);
            let visible = fixture.streamer.visible(0).unwrap();
            assert!(visible.is_near(camera.map(|axis| axis / 256.0), SLACK));
            assert!(visible.span >= *SPANS.start());
        }
        assert!(fixture.streamer.memory_retry.is_some());
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn the_smallest_box_waits_for_memory_when_it_cannot_move() {
        let mut fixture = Fixture::new(World::default(), 1);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.span = *SPANS.start();
        fixture.settle(camera, 0.0);
        let before = fixture.streamer.visible(0);
        let _hoard = exhaust(&fixture.streamer.storage);
        fixture.streamer.retry_delay = LONGEST_MEMORY_RETRY;
        camera[0] += 3.0 * SECTOR_EDGE as f64;
        fixture.settle(camera, 0.0);
        assert_eq!(fixture.streamer.visible(0), before);
        assert!(fixture.streamer.next_update().unwrap() > LOADING_CHECK);

        // Once the camera has left the box, the next one gets its memory.
        camera[0] += 30.0 * SECTOR_EDGE as f64;
        fixture.settle(camera, 0.0);
        assert_ne!(fixture.streamer.visible(0).unwrap(), before.unwrap());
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
            assert!(start.elapsed() < PATIENCE, "never moved");
            std::thread::sleep(Duration::from_millis(5));
        }
        fixture.settle(camera, 0.0);
        fixture.assert_matches_world(camera);
    }
}
