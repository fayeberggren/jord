//! One level: the sectors it holds, the box of them that is visible, and the next box.
//!
//! The visible box has no holes, because a new one takes its place only once every sector in
//! it is loaded. Both boxes share a torus of [`SLOTS`]^3 sectors, so a sector keeps its place
//! while it goes from one to the other.

use crate::{
    bits::{low_bits, set_bits},
    sector::SectorColumn,
    storage::{Allocation, Retired},
    terrain::FLAT_LEVEL,
    torus::{SLOTS, slot},
    workers::{BuiltColumn, ColumnJob, Tree},
    world::SECTOR_EDGE,
};
use std::{collections::BTreeMap, sync::Arc};

/// Those that show hills. From further away, a planet looks like a smooth ball.
pub const LEVELS: usize = FLAT_LEVEL as usize;
const LEVEL_SLOTS: usize = (SLOTS * SLOTS * SLOTS) as usize;
/// Entries in the sector tables of all levels.
pub const TABLE_ENTRIES: usize = LEVELS * LEVEL_SLOTS;
/// Sectors along x and z of the smallest and largest boxes that keep voxels small on the
/// screen. The largest leaves room in the torus for the sectors that enter when it moves.
pub const SPANS: std::ops::RangeInclusive<i64> = 20..=SLOTS - 4;
/// Sectors along x and z of the box a level starts with, which shows something of every
/// level early on.
pub const FIRST_SPAN: i64 = 12;
/// Sectors along y of all boxes that are not wider. A whole column costs little more than one
/// of its sectors, as its surface is worked out once. So boxes are as high from the start as
/// they will be, and higher than rays need, so that they seldom have to follow upwards or
/// downwards, where the whole box would change.
const HEIGHT: i64 = 52;
/// Sectors the camera may drift along x or z from a box's centre before the box follows.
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
    /// Sectors along x and z.
    pub span: i64,
}
impl LevelBox {
    /// Sectors along each edge.
    pub fn size(&self) -> [i64; 3] {
        Self::size_with(self.span)
    }
    fn size_with(span: i64) -> [i64; 3] {
        [span, HEIGHT.max(span), span]
    }
    /// Lowest sector of the group that contains the box's lowest sector.
    pub fn origin(&self) -> SectorPosition {
        self.minimum.map(|axis| axis & !(GROUP - 1))
    }
    pub fn contains(&self, position: SectorPosition) -> bool {
        let size = self.size();
        (0..3).all(|i| (0..size[i]).contains(&(position[i] - self.minimum[i])))
    }
    /// The rows of a column that are inside, as a mask of its torus.
    fn rows(&self, x: i64, z: i64) -> u64 {
        if self.contains([x, self.minimum[1], z]) {
            low_bits(self.size()[1] as u32).rotate_left(slot(self.minimum[1]) as u32)
        } else {
            0
        }
    }
    /// The x and z of every column. O(span^2).
    fn columns(self) -> impl Iterator<Item = [i64; 2]> {
        let [x0, _, z0] = self.minimum;
        (z0..z0 + self.span).flat_map(move |z| (x0..x0 + self.span).map(move |x| [x, z]))
    }
    /// Sectors from the centre to the camera, along each axis.
    fn drift(&self, camera: [f64; 3]) -> [f64; 3] {
        let size = self.size();
        std::array::from_fn(|i| (camera[i] - self.minimum[i] as f64 - size[i] as f64 / 2.0).abs())
    }
    /// Whether the camera, in sectors, is so close to the centre that the box can stay. A box
    /// that has to follow upwards or downwards then finds room in the torus.
    pub fn is_centred(&self, camera: [f64; 3]) -> bool {
        let [_, height, _] = self.size();
        let slack = ((height - self.span) as f64 / 2.0 + SLACK).min((SLOTS - height) as f64);
        let [x, y, z] = self.drift(camera);
        x.max(z) <= SLACK && y <= slack
    }
    /// Whether the camera, in sectors, is still well inside.
    fn is_useful(&self, camera: [f64; 3]) -> bool {
        let size = self.size();
        let drift = self.drift(camera);
        (0..3).all(|i| drift[i] <= size[i] as f64 / 2.0 - 1.0)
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

/// The square of how far the middle of a column is from the camera, both in sectors.
pub fn square_distance([x, z]: [i64; 2], camera: [f64; 3]) -> i64 {
    let offset = [x as f64 + 0.5 - camera[0], z as f64 + 0.5 - camera[2]];
    (offset[0] * offset[0] + offset[1] * offset[1]) as i64
}

fn column_index(x: i64, z: i64) -> usize {
    slot(z) * SLOTS as usize + slot(x)
}

/// The loaded sectors with one x and z. All are inside the level's visible or next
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

/// A box that is being loaded.
struct Target {
    bounds: LevelBox,
    /// Each job for the box refers to this until its result has been stored. The box is
    /// complete when no job does any more, and dropping it cancels those that are left.
    jobs: Arc<()>,
}
impl Target {
    fn has(&self, job: &ColumnJob) -> bool {
        (job.target.as_ref()).is_some_and(|target| target.as_ptr() == Arc::as_ptr(&self.jobs))
    }
}

pub struct Level {
    index: usize,
    columns: Vec<Column>,
    visible: Option<LevelBox>,
    /// Of `visible`.
    contents: Contents,
    /// A visible sector changed since `contents` was computed.
    is_stale: bool,
    target: Option<Target>,
    /// The memory of dropped sectors is free once this many frames completed.
    freed_after: u64,
    /// The next box has to wait for that.
    is_blocked: bool,
    /// Span of the last box that did not fit in memory. Others at least as wide wait until
    /// more memory is asked for.
    too_wide: Option<i64>,
}
impl Level {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            columns: (0..SLOTS * SLOTS).map(|_| Column::default()).collect(),
            visible: None,
            contents: Contents::default(),
            is_stale: false,
            target: None,
            freed_after: 0,
            is_blocked: false,
            too_wide: None,
        }
    }
    pub fn visible(&self) -> Option<LevelBox> {
        self.visible
    }
    pub fn contents(&self) -> &Contents {
        &self.contents
    }
    /// Whether another box is on its way.
    pub fn is_loading(&self) -> bool {
        self.target.is_some() || self.is_blocked
    }
    /// The visible box and the next one. Together they fit in the torus.
    fn boxes(&self) -> impl Iterator<Item = LevelBox> {
        let target = self.target.as_ref().map(|target| target.bounds);
        self.visible.into_iter().chain(target)
    }
    /// Whether a sector is loaded or being loaded.
    pub fn holds(&self, position: SectorPosition) -> bool {
        self.boxes().any(|bounds| bounds.contains(position))
    }
    /// The rows of a column that are loaded or being loaded, and a height below all of them.
    pub fn held(&self, [x, z]: [i64; 2]) -> Option<(u64, i64)> {
        let bottom = self.boxes().map(|bounds| bounds.minimum[1]).min()?;
        let rows = self
            .boxes()
            .fold(0, |rows, bounds| rows | bounds.rows(x, z));
        Some((rows, bottom))
    }
    /// The columns from the first ones to the last ones along x and z that hold anything, with
    /// the rows that are loaded. O(SLOTS^2).
    pub fn loaded(&self, first: [i64; 2], last: [i64; 2]) -> BTreeMap<[i64; 2], u64> {
        (self.boxes().flat_map(LevelBox::columns))
            .filter(|column| (0..2).all(|i| (first[i]..=last[i]).contains(&column[i])))
            .map(|[x, z]| ([x, z], self.columns[column_index(x, z)].loaded))
            .filter(|(_, rows)| *rows != 0)
            .collect()
    }
    /// Lets boxes try again that did not fit in memory.
    pub fn retry(&mut self) {
        self.too_wide = None;
    }

    /// Drops the boxes that the camera has left, or all if they are not `needed` any more, and
    /// publishes the next one once it is complete. Returns whether it did either.
    /// O(1), and O(SLOTS^2 * GROUPS) when something visible has changed.
    pub fn finish_boxes(
        &mut self,
        camera: [f64; 3],
        is_needed: bool,
        retired: &mut Retired,
    ) -> bool {
        let is_useful = |bounds: LevelBox| is_needed && bounds.is_useful(camera);
        let mut is_changed = false;
        self.is_blocked = false;
        // The box is useless once the camera has left it, and its slots are
        // needed elsewhere.
        if self
            .visible
            .take_if(|visible| !is_useful(*visible))
            .is_some()
        {
            is_changed = true;
            // What it held is enough for the next box.
            self.too_wide = None;
        }
        let is_over =
            |target: &mut Target| !is_useful(target.bounds) || Arc::weak_count(&target.jobs) == 0;
        if let Some(target) = self.target.take_if(is_over) {
            is_changed = true;
            if is_useful(target.bounds) {
                self.visible = Some(target.bounds);
            }
        }
        if is_changed {
            self.evict(retired);
            self.is_stale = true;
        }
        if self.is_stale {
            self.summarise();
        }
        is_changed
    }

    /// Starts loading the next box, of about `span` sectors along x and z, if the camera or
    /// the span calls for one and there is room, and returns the jobs for that. A visible box
    /// wider than `limit` takes too much memory.
    /// O(1), and O(SLOTS^2) if a box starts.
    pub fn start_box(
        &mut self,
        camera: [f64; 3],
        mut span: i64,
        limit: i64,
        completed: u64,
    ) -> Vec<ColumnJob> {
        if self.target.is_some() {
            return Vec::new();
        }
        if self.visible.is_none() {
            span = span.min(FIRST_SPAN);
        }
        let mut allowed = [[i64::MIN, i64::MAX]; 3];
        if let Some(visible) = self.visible {
            // Small changes of the field of view are no reason to shrink.
            if visible.span <= limit && span <= visible.span && span * 4 > visible.span * 3 {
                span = visible.span;
            }
            // Nothing wider fits, but a box of the same size may.
            if (self.too_wide).is_some_and(|failed| visible.span < failed && failed <= span) {
                span = visible.span;
            }
            if span == visible.span && visible.is_centred(camera) {
                return Vec::new();
            }
            // Old and new position must share the torus.
            let (before, after) = (visible.size(), LevelBox::size_with(span));
            allowed = std::array::from_fn(|i| {
                [before[i] - SLOTS, SLOTS - after[i]].map(|way| visible.minimum[i] + way)
            });
        }
        let size = LevelBox::size_with(span);
        let minimum = std::array::from_fn(|i| {
            let centred = (camera[i] - size[i] as f64 / 2.0).round() as i64;
            centred.clamp(allowed[i][0], allowed[i][1])
        });
        if self.too_wide.is_some_and(|failed| failed <= span) {
            return Vec::new();
        }
        self.is_blocked = completed < self.freed_after;
        if self.is_blocked {
            return Vec::new();
        }
        let target = Target {
            bounds: LevelBox { minimum, span },
            jobs: Arc::new(()),
        };
        let jobs = self.missing(&target, camera);
        self.target = Some(target);
        jobs
    }

    /// Gives the next box up if that is what a job without room was for, and returns the span
    /// of one that may fit. O(1), and O(SLOTS^2) if so.
    pub fn give_up(&mut self, job: &ColumnJob, retired: &mut Retired) -> Option<i64> {
        let span = self.target.take_if(|target| target.has(job))?.bounds.span;
        self.too_wide = Some(span);
        self.evict(retired);
        // As wide as the box that fitted, or a quarter narrower. Spans are even.
        let fitting = (self.visible.map(|visible| visible.span)).filter(|visible| *visible < span);
        Some(fitting.unwrap_or((span * 3 / 4) & !1))
    }

    /// Stores the sectors of a finished job that are still wanted. O(sectors * log patches).
    pub fn store(&mut self, built: BuiltColumn, retired: &mut Retired, update: &mut Update) {
        let job = &built.job;
        let SectorColumn { x, z, .. } = job.column;
        let index = column_index(x, z);
        let column = &mut self.columns[index];
        let inside = |bounds: LevelBox| {
            (set_bits(job.rows).filter(|row| bounds.contains(job.position(*row))))
                .fold(0, |rows, row| rows | 1 << row)
        };
        let visible = self.visible.map_or(0, inside);
        let next = (self.target.as_ref()).map_or(0, |target| inside(target.bounds));
        let wanted = if job.target.is_none() {
            visible | next
        } else if job.is_cancelled() {
            0
        } else {
            // What is loaded by now has been built again after an edit, which this job may
            // have missed.
            next & !column.loaded
        };
        let accepted = wanted & !built.failed;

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

        if accepted & visible != 0 {
            self.is_stale = true;
            update.changed = true;
            let replaced = set_bits(accepted & visible).map(|row| (self.index, job.position(row)));
            update.replaced.extend(replaced);
        }
    }

    /// Jobs for the sectors of a box that are not loaded. O(SLOTS^2).
    fn missing(&self, target: &Target, camera: [f64; 3]) -> Vec<ColumnJob> {
        let bounds = target.bounds;
        let is_growth = (self.visible).is_some_and(|visible| visible.span < bounds.span);
        let level = self.index as u32;
        let mut jobs = Vec::new();
        for [x, z] in bounds.columns() {
            let rows = bounds.rows(x, z) & !self.columns[column_index(x, z)].loaded;
            if rows == 0 {
                continue;
            }
            jobs.push(ColumnJob {
                priority: (is_growth, level, square_distance([x, z], camera)),
                column: SectorColumn { level, x, z },
                bottom: bounds.minimum[1],
                rows,
                target: Some(Arc::downgrade(&target.jobs)),
            });
        }
        jobs
    }

    /// Forgets the sectors outside the visible and the next box. O(SLOTS^2).
    fn evict(&mut self, retired: &mut Retired) {
        let mut kept = vec![0u64; self.columns.len()];
        for bounds in self.boxes() {
            for [x, z] in bounds.columns() {
                kept[column_index(x, z)] |= bounds.rows(x, z);
            }
        }
        for (column, kept) in self.columns.iter_mut().zip(kept) {
            retired.extend(column.take_trees(!kept));
            column.loaded &= kept;
            column.occupied &= kept;
        }
        self.freed_after = retired.submitted();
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
        let (mut lowest, mut highest, mut buried) = (u32::MAX, 0, visible.size()[1] as u32);
        for [x, z] in visible.columns() {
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
        contents.occupied = [lowest.min(highest), highest];
        contents.buried = buried * SECTOR_EDGE as u32;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        glsl::{self, fields},
        torus,
    };

    /// Index of a sector's table entry.
    pub fn table_index(level: usize, [x, y, z]: SectorPosition) -> usize {
        level * LEVEL_SLOTS + column_index(x, z) * SLOTS as usize + slot(y)
    }

    impl Level {
        /// The box that is being loaded.
        pub fn next(&self) -> Option<LevelBox> {
            self.target.as_ref().map(|target| target.bounds)
        }
        /// What a job for that box holds.
        pub fn next_job(&self) -> Option<std::sync::Weak<()>> {
            self.target
                .as_ref()
                .map(|target| Arc::downgrade(&target.jobs))
        }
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
                let rows = visible.rows(x, z);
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
