//! One level: the sectors it holds around the camera, and the box of them that is visible.
//!
//! The level's window follows the camera all the time, and what it lacks is built from the camera
//! outwards. The visible box has no holes: it is the part of the window around the camera where
//! every sector is loaded, and grows by one row of columns after the other. All sectors share a
//! torus of [`SLOTS`]^3, so they keep their places while the window moves on.

use crate::{
    bits::{low_bits, set_bits},
    sector::SectorColumn,
    storage::{Allocation, Retired},
    terrain::FLAT_LEVEL,
    torus::{SLOTS, slot},
    workers::{BuiltColumn, ColumnJob, Priority, Tree, Workers},
    world::SECTOR_EDGE,
};
use std::collections::BTreeMap;

/// Those that show hills. From further away, a planet looks like a smooth ball.
pub const LEVELS: usize = FLAT_LEVEL as usize;
const LEVEL_SLOTS: usize = (SLOTS * SLOTS * SLOTS) as usize;
/// Entries in the sector tables of all levels.
pub const TABLE_ENTRIES: usize = LEVELS * LEVEL_SLOTS;
/// Sectors along x and z of the smallest and largest windows that keep voxels small on the
/// screen. The largest leaves room in the torus.
pub const SPANS: std::ops::RangeInclusive<i64> = 20..=SLOTS - 4;
/// Sectors along y of all windows that are not wider. A whole column costs little more than one
/// of its sectors, as its surface is worked out once. So windows are higher than rays need, and
/// seldom have to follow upwards or downwards, where every column would change.
const HEIGHT: i64 = 52;
/// Sectors the camera may drift along x or z from a window's centre before the window follows.
pub const SLACK: f64 = 1.0;
/// Sectors along each edge of a [`Group`].
pub const GROUP: i64 = 4;
/// Groups along each edge of a level.
pub const GROUPS: usize = (SLOTS / GROUP) as usize;

/// In sectors of a level: along x and z of the map, and above sea level along y.
pub type SectorPosition = [i64; 3];

/// A box in sector coordinates of its level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelBox {
    pub minimum: SectorPosition,
    /// Sectors along each edge.
    pub size: [i64; 3],
}
impl LevelBox {
    /// Lowest sector of the group that contains the box's lowest sector.
    pub fn origin(&self) -> SectorPosition {
        self.minimum.map(|axis| axis & !(GROUP - 1))
    }
    pub fn contains(&self, position: SectorPosition) -> bool {
        (0..3).all(|i| (0..self.size[i]).contains(&(position[i] - self.minimum[i])))
    }
    /// The rows inside, as a mask of the torus.
    fn rows(&self) -> u64 {
        rows_between(self.minimum[1], self.minimum[1] + self.size[1])
    }
    /// The same for one column, which may be outside.
    fn rows_of(&self, [x, z]: [i64; 2]) -> u64 {
        if self.contains([x, self.minimum[1], z]) {
            self.rows()
        } else {
            0
        }
    }
    /// The x and z of every column. O(columns).
    fn columns(self) -> impl Iterator<Item = [i64; 2]> {
        let ([x0, _, z0], [width, _, depth]) = (self.minimum, self.size);
        (z0..z0 + depth).flat_map(move |z| (x0..x0 + width).map(move |x| [x, z]))
    }
    /// The columns next to one of the sides: before and behind the box along x, then along z.
    fn beside(&self, side: usize) -> Self {
        let mut beside = *self;
        let axis = side / 2 * 2;
        beside.minimum[axis] += if side.is_multiple_of(2) {
            -1
        } else {
            self.size[axis]
        };
        beside.size[axis] = 1;
        beside
    }
    /// The box with those.
    fn widened(&self, side: usize) -> Self {
        let mut wider = *self;
        let axis = side / 2 * 2;
        wider.minimum[axis] -= i64::from(side.is_multiple_of(2));
        wider.size[axis] += 1;
        wider
    }
    /// Sectors from a place to each of the sides, in the same order.
    fn ways(&self, place: [f64; 3]) -> [f64; 4] {
        std::array::from_fn(|side| {
            let axis = side / 2 * 2;
            let before = place[axis] - self.minimum[axis] as f64;
            if side % 2 == 0 {
                before
            } else {
                self.size[axis] as f64 - before
            }
        })
    }
    /// Sectors from a place to the closest side along x or z.
    pub fn reach(&self, place: [f64; 3]) -> f64 {
        self.ways(place).into_iter().fold(f64::INFINITY, f64::min)
    }
    /// Sectors from the centre to a place, along each axis.
    fn drift(&self, place: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| {
            (place[i] - self.minimum[i] as f64 - self.size[i] as f64 / 2.0).abs()
        })
    }
    /// Whether the camera, in sectors, is so close to the centre that a window can stay. One that
    /// has to follow upwards or downwards then finds room in the torus.
    pub fn is_centred(&self, camera: [f64; 3]) -> bool {
        let [width, height, _] = self.size;
        let slack = ((height - width) as f64 / 2.0 + SLACK).min((SLOTS - height) as f64);
        let [x, y, z] = self.drift(camera);
        x.max(z) <= SLACK && y <= slack
    }
    /// Whether the camera, in sectors, is well inside.
    fn is_around(&self, camera: [f64; 3]) -> bool {
        let drift = self.drift(camera);
        (0..3).all(|i| drift[i] <= self.size[i] as f64 / 2.0 - 1.0)
    }
    /// All rows of the columns that another box has as well.
    fn within(&self, other: &Self) -> Option<Self> {
        let mut inside = *self;
        for axis in [0, 2] {
            let ends = [self, other].map(|bounds| bounds.minimum[axis] + bounds.size[axis]);
            inside.minimum[axis] = self.minimum[axis].max(other.minimum[axis]);
            inside.size[axis] = ends[0].min(ends[1]) - inside.minimum[axis];
        }
        inside.size.iter().all(|size| *size > 0).then_some(inside)
    }
}
/// Rows from the first one to before the last one, as a mask of the torus.
fn rows_between(first: i64, end: i64) -> u64 {
    low_bits((end - first).clamp(0, SLOTS) as u32).rotate_left(slot(first) as u32)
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

/// What rays need to know about a mixed sector before they look inside.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableEntry {
    /// Address on the GPU.
    pub tree: u64,
    /// The slab of the tree's root, as [`root_slab`](crate::tree::root_slab) packs it.
    pub slab: u64,
}
/// New entries of the sector table, by index.
pub type Patches = BTreeMap<u32, TableEntry>;

/// What a new frame has to take in.
#[derive(Default)]
pub struct Update {
    /// To be written after the last frame has read the table and before the next one does.
    pub patches: Patches,
    /// Levels and positions of visible sectors that hold something else now.
    pub replaced: Vec<(usize, SectorPosition)>,
    /// Something visible changed, so that the last image is no longer right.
    pub changed: bool,
}
impl Update {
    /// Adds what came later. O(later changes * log patches).
    pub fn merge(&mut self, later: Self) {
        self.patches.extend(later.patches);
        self.replaced.extend(later.replaced);
        self.changed |= later.changed;
    }
}

fn column_index(x: i64, z: i64) -> usize {
    slot(z) * SLOTS as usize + slot(x)
}

/// The loaded sectors with one x and z. All are inside the level's visible box or its window,
/// which share the torus, so a row stands for exactly one sector.
#[derive(Default)]
struct Column {
    /// A bit for each row of the torus.
    loaded: u64,
    occupied: u64,
    /// Those that have changed since they were last asked for.
    outdated: u64,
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

/// What a level should hold.
#[derive(Clone, Copy, Debug)]
pub struct Demand {
    /// In sectors of the level.
    pub camera: [f64; 3],
    /// Sectors along x and z of the window. `None` if the level is of no use.
    pub span: Option<i64>,
    /// The widest window for which there is memory.
    pub limit: i64,
    /// Nothing more should be built: the camera would be gone before that is seen.
    pub is_passing: bool,
}

pub struct Level {
    index: usize,
    columns: Vec<Column>,
    /// Everything in here is loaded, or will be.
    window: Option<LevelBox>,
    /// All of it is loaded. It never reaches out of the window along x or z.
    visible: Option<LevelBox>,
    /// Of `visible`.
    contents: Contents,
    /// Rows of columns that have a job.
    asked: BTreeMap<[i64; 2], u64>,
    is_passing: bool,
    /// Something is missing or outdated that has no job yet.
    is_behind: bool,
    /// Sectors have come since the visible box was last looked for.
    is_growing: bool,
    /// A visible sector changed since `contents` was computed.
    is_stale: bool,
}
impl Level {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            columns: (0..SLOTS * SLOTS).map(|_| Column::default()).collect(),
            window: None,
            visible: None,
            contents: Contents::default(),
            asked: BTreeMap::new(),
            is_passing: false,
            is_behind: false,
            is_growing: false,
            is_stale: false,
        }
    }
    pub fn window(&self) -> Option<LevelBox> {
        self.window
    }
    pub fn visible(&self) -> Option<LevelBox> {
        self.visible
    }
    pub fn contents(&self) -> &Contents {
        &self.contents
    }
    /// Whether more is on its way, or will be.
    pub fn is_loading(&self) -> bool {
        self.is_behind
            || self.is_growing
            || self.is_passing && self.window.is_some()
            || self.has_jobs()
    }
    /// Whether something is on its way that has been asked for.
    pub fn has_jobs(&self) -> bool {
        !self.asked.is_empty()
    }
    fn boxes(&self) -> impl Iterator<Item = LevelBox> + use<> {
        self.visible.into_iter().chain(self.window)
    }
    /// The rows of a column that are loaded, or will be.
    fn kept(&self, column: [i64; 2]) -> u64 {
        self.boxes()
            .fold(0, |rows, bounds| rows | bounds.rows_of(column))
    }
}

/// What to load.
impl Level {
    /// Moves the window along with the camera, asks the `workers` for what it lacks now unless
    /// they are to wait, and makes the visible box as wide as it can be. A column may hold anything
    /// from the first sector that `open` returns to before the second one. All below are solid,
    /// and all above are air. Returns whether something visible has changed.
    /// O(1), and O(SLOTS^2 * (GROUPS + log jobs)) after any change.
    pub fn update(
        &mut self,
        demand: Demand,
        open: impl Fn([i64; 2]) -> [i64; 2],
        workers: Option<&Workers>,
        retired: &mut Retired,
    ) -> bool {
        let camera = demand.camera;
        let before = self.visible;
        let window = demand
            .span
            .map(|span| self.window_around(camera, span, demand.limit));
        self.visible = (self.visible.filter(|visible| visible.is_around(camera)))
            .zip(window)
            .and_then(|(visible, window)| visible.within(&window));
        if window != self.window || self.visible != before {
            self.window = window;
            self.evict(retired);
            (self.is_behind, self.is_growing) = (true, true);
        }
        if self.is_passing != demand.is_passing {
            (self.is_behind, self.is_passing) = (true, demand.is_passing);
        }
        if self.is_behind
            && let Some(workers) = workers
        {
            self.recall(workers);
            workers.submit(self.index, self.ask(camera, open));
            self.is_behind = false;
        }
        if std::mem::take(&mut self.is_growing) {
            let rows = |visible: LevelBox| visible.rows();
            let kept = self.visible.map(rows);
            self.visible = self.widest_box(camera);
            // The one that is given up may have had other rows.
            if kept.is_some() && self.visible.map(rows) != kept {
                self.evict(retired);
            }
        }
        let is_changed = self.visible != before;
        if std::mem::take(&mut self.is_stale) || is_changed {
            self.summarise();
        }
        is_changed
    }

    /// The window that a camera calls for: the one there is, as long as that will do. A window
    /// wider than `limit` takes too much memory. O(1).
    fn window_around(&self, camera: [f64; 3], span: i64, limit: i64) -> LevelBox {
        let mut span = span.min(limit);
        if let Some(window) = self.window {
            let [before, ..] = window.size;
            // Small changes of the field of view are no reason to shrink.
            if before <= limit && span <= before && span * 4 > before * 3 {
                span = before;
            }
            if span == before && window.is_centred(camera) {
                return window;
            }
        }
        let size = [span, HEIGHT.max(span), span];
        let mut minimum: [i64; 3] =
            std::array::from_fn(|i| (camera[i] - size[i] as f64 / 2.0).round() as i64);
        if let Some(visible) = self.visible {
            // Both must share the torus.
            let ends = [
                visible.minimum[1] + visible.size[1] - SLOTS,
                visible.minimum[1] + SLOTS - size[1],
            ];
            minimum[1] = minimum[1].clamp(ends[0], ends[1]);
        }
        LevelBox { minimum, size }
    }

    /// Jobs for all that is missing or outdated and has none, the closest first. O(SLOTS^2).
    fn ask(&mut self, camera: [f64; 3], open: impl Fn([i64; 2]) -> [i64; 2]) -> Vec<ColumnJob> {
        let Some(window) = self.window else {
            return Vec::new();
        };
        let bottom = (self.boxes()).fold(i64::MAX, |bottom, bounds| bottom.min(bounds.minimum[1]));
        let level = self.index as u32;
        let mut jobs = Vec::new();
        for [x, z] in window.columns() {
            let kept = self.kept([x, z]);
            let column = &mut self.columns[column_index(x, z)];
            let [first, end] = open([x, z]).map(|y| y.clamp(bottom, bottom + SLOTS));
            let missing = window.rows() & !column.loaded;
            let solid = missing & rows_between(bottom, first);
            let known = solid | missing & rows_between(end, bottom + SLOTS);
            if known != 0 {
                column.loaded |= known;
                column.occupied |= solid;
                self.is_growing = true;
            }
            let asked = self.asked.get(&[x, z]).copied().unwrap_or(0);
            let rows = (missing & !known | column.outdated & kept) & !asked;
            if rows == 0 || self.is_passing {
                continue;
            }
            column.outdated &= !rows;
            self.asked.insert([x, z], asked | rows);
            jobs.push(ColumnJob {
                priority: Priority::new(level, [x, z], camera),
                column: SectorColumn { level, x, z },
                bottom,
                rows,
            });
        }
        jobs
    }
    /// Takes back all jobs that no worker has begun. O(jobs * (SLOTS + log jobs)).
    pub fn recall(&mut self, workers: &Workers) {
        for job in workers.recall(self.index) {
            self.take_back(&job, job.rows);
        }
    }
    /// Takes note that some rows no longer have a job. O(log jobs).
    fn finish(&mut self, SectorColumn { x, z, .. }: SectorColumn, rows: u64) {
        if let Some(asked) = self.asked.get_mut(&[x, z]) {
            *asked &= !rows;
            if *asked == 0 {
                self.asked.remove(&[x, z]);
            }
        }
    }
    /// The same if they have not been built. O(rows + log jobs).
    fn take_back(&mut self, job: &ColumnJob, rows: u64) {
        let SectorColumn { x, z, .. } = job.column;
        self.finish(job.column, rows);
        let lost = rows & self.inside(job);
        let column = &mut self.columns[column_index(x, z)];
        // What is loaded had a job because it is out of date.
        column.outdated |= lost & column.loaded;
        self.is_behind |= lost != 0;
    }
    /// The rows of a job that the level still has a place for. O(rows).
    fn inside(&self, job: &ColumnJob) -> u64 {
        self.boxes()
            .fold(0, |rows, bounds| rows | job.inside(&bounds))
    }

    /// The visible box as wide as it can be around the camera: the one there is and what has come
    /// beside it, or another one with the rows of the window, if that has as many columns.
    /// O(SLOTS^2).
    fn widest_box(&self, camera: [f64; 3]) -> Option<LevelBox> {
        let window = self.window?;
        let mut widest = self
            .visible
            .map(|visible| self.widened(visible, window, camera));
        if widest.is_none_or(|widest| widest.rows() != window.rows()) {
            let [x, _, z] = camera.map(|axis| axis.floor() as i64);
            let first = LevelBox {
                minimum: [x - 1, window.minimum[1], z - 1],
                size: [3, window.size[1], 3],
            };
            if self.is_complete(first) {
                let other = self.widened(first, window, camera);
                let columns = |bounds: LevelBox| bounds.size[0] * bounds.size[2];
                if widest.is_none_or(|widest| columns(widest) <= columns(other)) {
                    widest = Some(other);
                }
            }
        }
        widest
    }
    /// Adds complete rows of columns to a box, on the side closest to the camera first.
    /// O(columns of the result).
    fn widened(&self, mut bounds: LevelBox, window: LevelBox, camera: [f64; 3]) -> LevelBox {
        let mut is_open = [true; 4];
        loop {
            let ways = bounds.ways(camera);
            let closest = (0..4)
                .filter(|side| is_open[*side])
                .min_by(|a, b| ways[*a].total_cmp(&ways[*b]));
            let Some(side) = closest else {
                return bounds;
            };
            let beside = bounds.beside(side);
            is_open[side] = beside.within(&window) == Some(beside) && self.is_complete(beside);
            if is_open[side] {
                bounds = bounds.widened(side);
            }
        }
    }
    /// Whether all sectors of a box are loaded. O(columns).
    fn is_complete(&self, bounds: LevelBox) -> bool {
        let rows = bounds.rows();
        bounds
            .columns()
            .all(|[x, z]| self.columns[column_index(x, z)].loaded & rows == rows)
    }

    /// Forgets the sectors outside the visible box and the window. O(SLOTS^2).
    fn evict(&mut self, retired: &mut Retired) {
        let mut kept = vec![0u64; self.columns.len()];
        for bounds in self.boxes() {
            for [x, z] in bounds.columns() {
                kept[column_index(x, z)] |= bounds.rows();
            }
        }
        for (column, kept) in self.columns.iter_mut().zip(kept) {
            retired.extend(column.take_trees(!kept));
            column.loaded &= kept;
            column.occupied &= kept;
            column.outdated &= kept;
        }
    }
}

/// What has been built, and what has to be built again.
impl Level {
    /// Has a sector built again that shows an edited voxel. O(1).
    pub fn outdate(&mut self, [x, y, z]: SectorPosition) {
        if self.boxes().any(|bounds| bounds.contains([x, y, z])) {
            self.columns[column_index(x, z)].outdated |= 1 << slot(y);
            self.is_behind = true;
        }
    }
    /// Has all loaded sectors built again that lie between the first and the last columns.
    /// O(SLOTS^2).
    pub fn outdate_columns(&mut self, first: [i64; 2], last: [i64; 2]) {
        let Some(window) = self.window else {
            return;
        };
        let is_between =
            |column: &[i64; 2]| (0..2).all(|i| (first[i]..=last[i]).contains(&column[i]));
        for [x, z] in window.columns().filter(is_between) {
            let column = &mut self.columns[column_index(x, z)];
            column.outdated |= column.loaded;
            self.is_behind |= column.loaded != 0;
        }
    }

    /// Drops what a job has built from something that is no longer there. O(sectors).
    pub fn discard(&mut self, built: BuiltColumn, retired: &mut Retired) {
        self.take_back(&built.job, built.job.rows);
        retired.extend(built.trees.into_iter().map(|tree| tree.allocation));
    }
    /// Stores the sectors of a finished job that are still wanted. O(sectors * log patches).
    pub fn store(&mut self, built: BuiltColumn, retired: &mut Retired, update: &mut Update) {
        let job = &built.job;
        let SectorColumn { x, z, .. } = job.column;
        let index = column_index(x, z);
        let visible = (self.visible).map_or(0, |visible| job.inside(&visible));
        let accepted = self.inside(job) & !built.failed;
        self.finish(job.column, job.rows);
        self.take_back(job, built.failed);
        let column = &mut self.columns[index];
        retired.extend(column.take_trees(accepted));
        let (trees, unwanted): (Vec<_>, Vec<_>) =
            (built.trees.into_iter()).partition(|tree| accepted >> tree.row & 1 == 1);
        retired.extend(unwanted.into_iter().map(|tree| tree.allocation));
        for tree in &trees {
            let slot = self.index * LEVEL_SLOTS + index * SLOTS as usize + tree.row as usize;
            let entry = TableEntry {
                tree: tree.allocation.address(),
                slab: tree.slab,
            };
            update.patches.insert(slot as u32, entry);
        }
        column.trees.extend(trees);
        column.loaded |= accepted;
        column.occupied = column.occupied & !accepted | built.occupied & accepted;
        self.is_growing = true;
        // What has changed meanwhile waited for this job.
        self.is_behind |= column.outdated != 0;

        if accepted & visible != 0 {
            self.is_stale = true;
            update.changed = true;
            let replaced = set_bits(accepted & visible).map(|row| (self.index, job.position(row)));
            update.replaced.extend(replaced);
        }
    }

    /// Recomputes what the visible box's sectors add up to. O(SLOTS^2 * GROUPS).
    fn summarise(&mut self) {
        self.is_stale = false;
        let contents = &mut self.contents;
        contents.version += 1;
        contents.groups.fill(Group::default());
        (contents.occupied, contents.buried) = ([0; 2], 0);
        let Some(visible) = self.visible else {
            return;
        };
        let origin = visible.origin();
        let y0 = visible.minimum[1];
        let turn = slot(y0) as u32;
        let (mut lowest, mut highest, mut buried) = (u32::MAX, 0, visible.size[1] as u32);
        for [x, z] in visible.columns() {
            let column = &self.columns[column_index(x, z)];
            let rows = visible.rows();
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
        contents.occupied = [lowest.min(highest), highest];
        contents.buried = buried * SECTOR_EDGE as u32;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        globe::Map,
        glsl::{self, fields},
        torus,
        world::World,
    };

    /// Index of a sector's table entry.
    pub fn table_index(level: usize, [x, y, z]: SectorPosition) -> usize {
        level * LEVEL_SLOTS + column_index(x, z) * SLOTS as usize + slot(y)
    }

    impl Level {
        /// Number of loaded trees.
        pub fn tree_count(&self) -> usize {
            self.columns.iter().map(|column| column.trees.len()).sum()
        }
        /// Position and table entry of every tree in the visible box, which has to be complete.
        pub fn visible_trees(&self) -> Vec<(SectorPosition, TableEntry)> {
            let mut trees = Vec::new();
            for (visible, [x, z]) in (self.visible.into_iter())
                .flat_map(|visible| visible.columns().map(move |column| (visible, column)))
            {
                let column = &self.columns[column_index(x, z)];
                let rows = visible.rows();
                assert_eq!(column.loaded & rows, rows);
                for tree in column.trees.iter().filter(|tree| rows >> tree.row & 1 == 1) {
                    let position = [x, torus::sector(visible.minimum[1], tree.row), z];
                    let entry = TableEntry {
                        tree: tree.allocation.address(),
                        slab: tree.slab,
                    };
                    trees.push((position, entry));
                }
            }
            trees
        }
    }
    /// The result of a job that has found only solid ground.
    fn built(job: ColumnJob) -> BuiltColumn {
        BuiltColumn {
            map: Map::new(World::default().globe(), [0.0, 1.0, 0.0]),
            occupied: job.rows,
            trees: Vec::new(),
            failed: 0,
            job,
        }
    }

    #[test]
    fn a_sector_has_one_job_at_a_time() {
        let mut level = Level::new(0);
        level.window = Some(LevelBox {
            minimum: [-3, -26, -3],
            size: [6, 52, 6],
        });
        let ask = |level: &mut Level| level.ask([0.5; 3], |_| [-1, 1]);
        let first = 1 << slot(-1) | 1 << slot(0);
        let mut jobs = ask(&mut level);
        assert_eq!(jobs.len(), 36);
        assert!(jobs.iter().all(|job| job.rows == first));
        assert!(ask(&mut level).is_empty());

        // An edit waits for the job that may have missed it.
        level.outdate([0, 0, 0]);
        assert!(ask(&mut level).is_empty());
        let index = (jobs.iter())
            .position(|job| [job.column.x, job.column.z] == [0; 2])
            .unwrap();
        level.store(
            built(jobs.swap_remove(index)),
            &mut Retired::default(),
            &mut Update::default(),
        );
        assert!(level.is_behind);
        let more = ask(&mut level);
        assert_eq!((more.len(), more[0].rows), (1, 1 << slot(0)));

        // So does one that nobody has begun, unless it is taken back.
        level.outdate([0, 0, 0]);
        assert!(ask(&mut level).is_empty());
        level.take_back(&more[0], more[0].rows);
        assert_eq!(ask(&mut level)[0].rows, 1 << slot(0));
    }

    #[test]
    fn the_visible_box_grows_by_what_is_complete() {
        let mut level = Level::new(0);
        let window = LevelBox {
            minimum: [-6, -26, -6],
            size: [12, 52, 12],
        };
        level.window = Some(window);
        let load = |level: &mut Level, [x, z]: [i64; 2]| {
            level.columns[column_index(x, z)].loaded = window.rows();
            level.visible = level.widest_box([0.5; 3]);
        };
        for [x, z] in window.columns() {
            if x < 3 && [x, z] != [-1, -1] && [x, z] != [0, 4] {
                load(&mut level, [x, z]);
            }
        }
        // Without one of the columns around the camera, there is no box.
        assert_eq!(level.visible, None);
        load(&mut level, [-1, -1]);
        let expected = |minimum: [i64; 2], size: [i64; 2]| LevelBox {
            minimum: [minimum[0], -26, minimum[1]],
            size: [size[0], 52, size[1]],
        };
        assert_eq!(level.visible, Some(expected([-6, -6], [9, 10])));
        load(&mut level, [0, 4]);
        assert_eq!(level.visible, Some(expected([-6, -6], [9, 12])));
        for z in -6..6 {
            load(&mut level, [3, z]);
        }
        assert_eq!(level.visible, Some(expected([-6, -6], [10, 12])));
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
}
