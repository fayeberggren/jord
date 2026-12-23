//! Keeps nested boxes of voxels loaded around the camera.
//!
//! The boxes lie in the flat [`Map`] of the planet, where the camera's place never jumps.
//! [`Level`] `n` is a box of sectors whose voxels have an edge of 2^n full-size ones.
//! [`Workers`] build the sectors; [`Streamer::update`] only decides what to load, and in how
//! much memory.
//!
//! Each level has a table of sectors that the shaders read. It changes only as part of a
//! frame, by [`Update::patches`], so frames in flight never see a change. The memory of a
//! dropped sector is free once they have finished.

use crate::{
    globe::Map,
    level::{Contents, FIRST_SPAN, LEVELS, Level, LevelBox, SLACK, SPANS, Update, square_distance},
    placement::{columns_with, is_shown_alike},
    sector::{Scene, SectorColumn},
    storage::{Retired, SectorStorage},
    terrain::Terrain,
    torus::slot,
    vector::Vector,
    view::View,
    workers::{BuiltColumn, ColumnJob, Priority, Workers},
    world::{MAXIMUM_EDIT_LEVEL, SECTOR_EDGE, Voxel, VoxelCoordinate, World},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

/// How long to wait before asking for more memory again. The wait doubles each time
/// there is still none.
const MEMORY_RETRY: Duration = Duration::from_secs(5);
const LONGEST_MEMORY_RETRY: Duration = Duration::from_secs(320);
/// How much further than the furthest visible ground boxes reach, so that they are wide enough
/// for a while when the camera rises.
const SPARE_REACH: f64 = 1.1;
/// How often to look after a box that is loading.
const LOADING_CHECK: Duration = Duration::from_millis(10);

/// Frames are counted from one; `completed` never exceeds `submitted`.
#[derive(Clone, Copy, Debug)]
pub struct FrameProgress {
    pub submitted: u64,
    pub completed: u64,
}

/// How wide boxes may be in the memory there is.
struct MemoryLimit {
    /// Span asked for last, and the widest one to try.
    wanted: i64,
    span: i64,
    /// When to try again after memory ran out, and how long to wait the next time.
    retry: Option<Instant>,
    delay: Duration,
}
impl MemoryLimit {
    /// Whether memory has kept boxes small and may be tried again.
    fn may_grow(&self) -> bool {
        self.span < self.wanted && self.retry.is_none()
    }
    /// Waits before more memory is asked for. `fitting` is the span that may still fit.
    fn run_out(&mut self, fitting: Option<i64>) {
        if let Some(fitting) = fitting {
            self.span = self.span.min(fitting).max(*SPANS.start());
        }
        if self.retry.is_none() {
            eprintln!("Jord: graphics memory is full; distant terrain gets less detail");
            self.retry = Some(Instant::now() + self.delay);
            self.delay = (self.delay * 2).min(LONGEST_MEMORY_RETRY);
        }
    }
}

/// Some rows of some columns: a bit for each, by its place in the torus.
type Rows = BTreeMap<SectorColumn, u64>;

/// The sectors that have to be built again, as an edit changed them or the map shows something
/// else there now.
#[derive(Default)]
struct Rebuilds {
    waiting: Rows,
    /// Those with a job. Further changes wait for it, so that a sector which changes all the
    /// time never takes more than one worker.
    building: Rows,
    /// Those that did not fit in memory. They look as before until there is room.
    postponed: Rows,
}
impl Rebuilds {
    /// O(log columns).
    fn add(&mut self, column: SectorColumn, rows: u64) {
        *self.waiting.entry(column).or_default() |= rows;
    }
    /// Jobs for the waiting sectors, one for all in a column. Those that no level holds are
    /// forgotten. `held` returns what [`Level::held`] does, and `priority` that of a column.
    /// O(columns * log columns).
    fn start(
        &mut self,
        held: impl Fn(SectorColumn) -> Option<(u64, i64)>,
        priority: impl Fn(SectorColumn) -> Priority,
    ) -> Vec<ColumnJob> {
        let mut jobs = Vec::new();
        for (column, rows) in std::mem::take(&mut self.waiting) {
            let building = self.building.get(&column).copied().unwrap_or(0);
            if rows & building != 0 {
                self.waiting.insert(column, rows & building);
            }
            let (held, bottom) = held(column).unwrap_or_default();
            let ready = rows & held & !building;
            if ready != 0 {
                self.building.insert(column, building | ready);
                jobs.push(ColumnJob {
                    priority: priority(column),
                    column,
                    bottom,
                    rows: ready,
                    target: None,
                });
            }
        }
        jobs
    }
    /// Takes in what became of a job from here. O(log columns).
    fn finish(&mut self, built: &BuiltColumn) {
        let column = built.job.column;
        if let Some(building) = self.building.get_mut(&column) {
            *building &= !built.job.rows;
            if *building == 0 {
                self.building.remove(&column);
            }
        }
        if built.failed != 0 {
            *self.postponed.entry(column).or_default() |= built.failed;
        }
    }
    /// Lets sectors try again that did not fit in memory. O(postponed columns * log columns).
    fn retry(&mut self) {
        for (column, rows) in std::mem::take(&mut self.postponed) {
            self.add(column, rows);
        }
    }
    fn is_loading(&self) -> bool {
        !(self.waiting.is_empty() && self.building.is_empty())
    }
}

pub struct Streamer {
    scene: Arc<RwLock<Scene>>,
    /// The scene's, and the [range](World::range) of its world.
    terrain: Terrain,
    range: [f64; 2],
    map: Map,
    /// On the map, in full-size voxels: along x and z, and above sea level along y.
    camera: [f64; 3],
    storage: Arc<SectorStorage>,
    workers: Workers,
    levels: [Level; LEVELS],
    /// Whether the visible boxes reach as far as the camera sees.
    is_covered: bool,
    rebuilds: Rebuilds,
    retired: Retired,
    memory: MemoryLimit,
}
impl Streamer {
    /// `notify` runs on a worker thread whenever a result is waiting.
    pub fn new(
        world: World,
        storage: SectorStorage,
        workers: usize,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let (terrain, range) = (world.terrain(), world.range());
        let map = Map::new(terrain.globe(), [0.0, 1.0, 0.0]);
        let scene = Arc::new(RwLock::new(Scene { world, map }));
        let storage = Arc::new(storage);
        Ok(Self {
            workers: Workers::new(workers, &scene, &storage, notify)?,
            scene,
            terrain,
            range,
            map,
            camera: [0.0; 3],
            storage,
            levels: std::array::from_fn(Level::new),
            is_covered: false,
            rebuilds: Rebuilds::default(),
            retired: Retired::default(),
            memory: MemoryLimit {
                wanted: 0,
                span: *SPANS.end(),
                retry: None,
                delay: MEMORY_RETRY,
            },
        })
    }

    pub fn terrain(&self) -> Terrain {
        self.terrain
    }
    /// As [`World::range`].
    pub fn range(&self) -> [f64; 2] {
        self.range
    }
    /// How the planet was rolled out in the last update.
    pub fn map(&self) -> &Map {
        &self.map
    }
    /// Where the camera was then: on the map along x and z, and above sea level along y, in
    /// full-size voxels.
    pub fn camera(&self) -> [f64; 3] {
        self.camera
    }
    pub fn visible(&self, level: usize) -> Option<LevelBox> {
        self.levels[level].visible()
    }
    /// Whether the visible boxes hold all ground that the camera can see.
    pub fn is_covered(&self) -> bool {
        self.is_covered
    }
    pub fn contents(&self, level: usize) -> &Contents {
        self.levels[level].contents()
    }
    /// Whether more will appear without a change of the view.
    pub fn is_loading(&self) -> bool {
        self.rebuilds.is_loading()
            || self.memory.may_grow()
            || self.levels.iter().any(Level::is_loading)
    }
    /// How soon [`Self::update`] should run again even if the view stays the same;
    /// `None` when everything that should be visible is.
    pub fn next_update(&self) -> Option<Duration> {
        if self.is_loading() {
            return Some(LOADING_CHECK);
        }
        (self.memory.retry).map(|retry| retry.saturating_duration_since(Instant::now()))
    }

    /// Changes one voxel; the affected sectors are rebuilt in the background. The cost of
    /// [`World::set_voxel`], and O(log columns to rebuild).
    pub fn set_voxel(&mut self, p: VoxelCoordinate, value: Voxel) -> bool {
        let mut scene = self.scene.write().unwrap();
        let changed = scene.world.set_voxel(p, value);
        self.range = scene.world.range();
        drop(scene);
        if changed {
            let globe = self.terrain.globe();
            for level in 0..self.terrain.levels().min(MAXIMUM_EDIT_LEVEL + 1) {
                let y = (p.y >> level).div_euclid(SECTOR_EDGE as i64);
                for column in columns_with(globe, &self.map, p.face, [p.x, p.z], level) {
                    if self.levels[level as usize].holds([column.x, y, column.z]) {
                        self.rebuilds.add(column, 1 << slot(y));
                    }
                }
            }
        }
        changed
    }

    /// Moves the map along with a direction from the planet's centre. The squares that show
    /// something else now than `before` are out of the camera's sight, but may come into it
    /// soon. O(1), and O(SLOTS^2 * log columns) for each level if there are any.
    fn follow(&mut self, direction: Vector) -> [f64; 2] {
        let globe = self.terrain.globe();
        let before = self.map;
        let place = self.map.follow(globe, direction);
        if self.map == before {
            return place;
        }
        self.scene.write().unwrap().map = self.map;
        let squares: BTreeSet<_> = (before.tiles().chain(self.map.tiles()))
            .map(|(square, _)| square)
            .filter(|square| before.tile(*square) != self.map.tile(*square))
            .collect();
        for (level, state) in (0..self.terrain.levels()).zip(&self.levels) {
            let edge = globe.edge >> level;
            for square in &squares {
                let [first, last] = [0, edge - 1].map(|inside| {
                    square.map(|axis| (axis * edge + inside).div_euclid(SECTOR_EDGE as i64))
                });
                for ([x, z], rows) in state.loaded(first, last) {
                    self.rebuilds.add(SectorColumn { level, x, z }, rows);
                }
            }
        }
        place
    }

    /// Advances streaming without blocking.
    /// O((finished and freed sectors + columns to rebuild) * log of these), and
    /// O(SLOTS^2 * (GROUPS + log pending jobs)) for each level that changes.
    pub fn update(&mut self, view: View, frames: FrameProgress) -> Update {
        let mut update = Update::default();
        let [x, z] = self.follow(view.direction);
        let globe = self.terrain.globe();
        let camera = [x, globe.height(view.distance), z];
        let finest = view.finest(globe.distance(self.range[1]));
        self.camera = camera;
        (self.retired).advance(frames.submitted, frames.completed, &self.storage);
        while let Some(built) = self.workers.finished() {
            self.accept(built, &mut update);
        }
        if (self.memory.retry.take_if(|retry| *retry <= Instant::now())).is_some() {
            self.levels.iter_mut().for_each(Level::retry);
            self.rebuilds.retry();
        }
        let in_sectors = |level: u32| {
            let edge = SECTOR_EDGE as f64 * f64::from(1u32 << level);
            camera.map(|axis| axis / edge)
        };
        let levels = &self.levels;
        self.workers.submit(self.rebuilds.start(
            |SectorColumn { level, x, z }| levels[level as usize].held([x, z]),
            |SectorColumn { level, x, z }| {
                (false, level, square_distance([x, z], in_sectors(level)))
            },
        ));

        self.memory.wanted = view.span;
        // Step by step, so that running out again costs little.
        if self.memory.may_grow() && !self.levels.iter().any(Level::is_loading) {
            self.memory.span += 2;
        }
        let limit = self.memory.span;
        self.is_covered = false;
        let mut is_enough = false;
        for (index, level) in (0..self.terrain.levels()).zip(&mut self.levels) {
            let scale = SECTOR_EDGE as f64 * f64::from(1u32 << index);
            // No further than to behind the horizon.
            let furthest = 2 * (SPARE_REACH * view.reach / scale + SLACK).ceil() as i64;
            let wanted = furthest.min(view.span).min(limit).max(FIRST_SPAN);
            let camera = in_sectors(index);
            // One that the camera has just risen above may soon be needed again.
            let is_needed = index + 1 >= finest;
            update.changed |= level.finish_boxes(camera, is_needed, &mut self.retired);
            // A level is needed when it reaches the ground, and the finer boxes end before the
            // horizon as they are now.
            if index < finest || is_enough {
                continue;
            }
            (self.workers).submit(level.start_box(camera, wanted, limit, frames.completed));
            let visible = level.visible();
            let span = visible.map_or(FIRST_SPAN, |visible| visible.span);
            is_enough = (span as f64 / 2.0 - SLACK) * scale >= view.reach;
            self.is_covered = is_enough && visible.is_some();
        }
        if self.memory.retry.is_none() && !self.is_loading() {
            self.memory.delay = MEMORY_RETRY;
        }
        update
    }

    /// Takes in a finished job. O(sectors * log patches + log(columns to rebuild)), and
    /// O(SLOTS^2) when a box did not fit in memory.
    fn accept(&mut self, built: BuiltColumn, update: &mut Update) {
        let maps = [&built.map, &self.map];
        if maps[0] != maps[1] && !is_shown_alike(self.terrain.globe(), maps, built.job.column) {
            // The map has changed since the job began, so it has to be done again.
            let trees = built.trees.into_iter();
            self.retired.extend(trees.map(|tree| tree.allocation));
            self.workers.submit(vec![built.job]);
            return;
        }
        let level = &mut self.levels[built.job.column.level as usize];
        if built.failed != 0 && !built.job.is_cancelled() {
            (self.memory).run_out(level.give_up(&built.job, &mut self.retired));
        }
        if built.job.target.is_none() {
            self.rebuilds.finish(&built);
        }
        level.store(built, &mut self.retired, update);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        camera::Camera,
        globe::Face,
        level::{
            GROUP, GROUPS, Patches, SectorPosition, TABLE_ENTRIES, TableEntry, tests::table_index,
        },
        sector::SectorContent,
        shape::Shape,
        storage::tests::{exhaust, host_storage, read},
        terrain::{DEFAULT_SEED, solid_top},
        tree::tree_voxel,
        vector::unit,
        workers::Tree,
    };
    use std::{collections::VecDeque, sync::Weak};

    const SPAN: i64 = 28;
    /// The face that the camera is above, which the map shows as it is. Places in these tests
    /// count from its middle, in full-size voxels.
    const UP: [f64; 3] = [0.0, 1.0, 0.0];
    fn middle(world: &World) -> i64 {
        world.globe().edge / 2
    }
    /// So far, in full-size voxels, that level 0 is as wide as it may be. Others lie behind it.
    const FAR: f64 = 30.0 * SECTOR_EDGE as f64;
    /// After which something waits for what never comes, however busy the computer is.
    const PATIENCE: Duration = Duration::from_secs(120);

    /// A frame that the graphics card has yet to draw. It may get to it at any time until the
    /// frame counts as completed.
    struct Frame {
        patches: Patches,
        /// Index, entry, and root of every visible tree.
        trees: Vec<(usize, TableEntry, [u64; 4])>,
    }
    struct Fixture {
        streamer: Streamer,
        table: Vec<TableEntry>,
        /// What has changed since the last frame.
        update: Update,
        in_flight: VecDeque<Frame>,
        frames: FrameProgress,
        span: i64,
        /// Where the middle of the face is on the map.
        middle: i64,
    }
    impl Fixture {
        fn new(world: World, blocks: usize) -> Self {
            Self {
                middle: middle(&world),
                streamer: Streamer::new(world, host_storage(blocks), 4, || {}).unwrap(),
                table: vec![TableEntry::default(); TABLE_ENTRIES],
                update: Update::default(),
                in_flight: VecDeque::new(),
                frames: FrameProgress {
                    submitted: 0,
                    completed: 0,
                },
                span: SPAN,
            }
        }
        fn frame(&mut self, [x, height, z]: [f64; 3], reach: f64) {
            let globe = self.streamer.terrain().globe();
            self.show(View {
                direction: globe.direction(Face::of(UP).tile(), [x, z]),
                distance: globe.distance(height),
                reach,
                span: self.span,
            });
        }
        /// Submits one frame, with one more still in flight.
        fn show(&mut self, view: View) {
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
                self.table[*index as usize] = *entry;
            }
            for (index, entry, root) in &frame.trees {
                assert_eq!(self.table[*index], *entry, "entry {index}");
                assert_eq!(read(entry.tree, 4), root, "tree {index}");
            }
            self.frames.completed += 1;
        }
        /// The trees in all visible boxes.
        fn visible_trees(&self) -> Vec<(usize, TableEntry, [u64; 4])> {
            let trees = |(level, state): (usize, &Level)| {
                (state.visible_trees().into_iter()).map(move |(position, entry)| {
                    let root = read(entry.tree, 4).try_into().unwrap();
                    (table_index(level, position), entry, root)
                })
            };
            self.streamer
                .levels
                .iter()
                .enumerate()
                .flat_map(trees)
                .collect()
        }
        /// A position in the sectors of level 0.
        fn in_sectors(&self, camera: [f64; 3]) -> [f64; 3] {
            let middle = self.middle as f64;
            [camera[0] + middle, camera[1], camera[2] + middle].map(|axis| axis / 256.0)
        }
        /// Hands in a finished job for one sector of level 0, after an edit or for a box.
        fn finish(
            &mut self,
            [x, y, z]: SectorPosition,
            target: Option<Weak<()>>,
            content: SectorContent,
        ) {
            let row = slot(y) as u32;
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
                map: *self.streamer.map(),
                job: ColumnJob {
                    priority: Default::default(),
                    column: SectorColumn { level: 0, x, z },
                    bottom: y,
                    rows: 1 << row,
                    target,
                },
                occupied: u64::from(content != SectorContent::Air) << row,
                trees: tree.into_iter().collect(),
                failed: 0,
            };
            let FrameProgress {
                submitted,
                completed,
            } = self.frames;
            let streamer = &mut self.streamer;
            (streamer.retired).advance(submitted, completed, &streamer.storage);
            streamer.accept(built, &mut self.update);
        }
        /// Lets the next box of a level run out of memory, of which there is none for a while.
        fn refuse(&mut self, level: usize) {
            let state = &self.streamer.levels[level];
            let [x, y, z] = state.next().unwrap().minimum;
            let level = level as u32;
            let job = ColumnJob {
                priority: Default::default(),
                column: SectorColumn { level, x, z },
                bottom: y,
                rows: 1 << slot(y),
                target: state.next_job(),
            };
            let built = BuiltColumn {
                map: *self.streamer.map(),
                occupied: job.rows,
                trees: Vec::new(),
                failed: job.rows,
                job,
            };
            self.streamer.accept(built, &mut self.update);
            self.streamer.memory.retry = Some(Instant::now() + PATIENCE);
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
        fn voxel(&self, level: usize, [x, y, z]: [i64; 3]) -> Option<bool> {
            let voxel = [x + (self.middle >> level), y, z + (self.middle >> level)];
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
                let index = table_index(level, sector);
                let mut patches = self.in_flight.iter().rev().map(|frame| &frame.patches);
                let entry = (patches
                    .find_map(|patches| patches.get(&(index as u32)))
                    .copied())
                .unwrap_or(self.table[index]);
                let words = read(entry.tree, 60_000);
                tree_voxel(words, voxel.map(|axis| (axis & 255) as usize))
            } else {
                is_occupied
            };
            assert!(!solid || (contents.occupied[0]..contents.occupied[1]).contains(&row));
            assert!(solid || row >= contents.buried);
            Some(solid)
        }
        /// The column of a face that is shown at a place, if that is in sight.
        fn column(&self, place: [i64; 2]) -> Option<(Face, [i64; 2])> {
            let edge = self.streamer.terrain().globe().edge;
            let place = place.map(|axis| axis + self.middle);
            let tile = (self.streamer.map()).tile(place.map(|axis| axis.div_euclid(edge)))?;
            let inside = place.map(|axis| axis.rem_euclid(edge));
            Some((tile.face(), tile.kept(edge, inside)))
        }
        fn assert_matches_world(&self, camera: [f64; 3]) {
            let world = &self.streamer.scene.read().unwrap().world;
            for i in 0..400i64 {
                let place = [
                    camera[0] as i64 + (i * 7919) % 6000 - 3000,
                    camera[2] as i64 + (i * 104_729) % 6000 - 3000,
                ];
                let Some((face, [x, z])) = self.column(place) else {
                    continue;
                };
                let height = i64::from(solid_top(world.terrain().height(face, [x, z]), 0));
                for y in [height - 1, height, camera[1] as i64 + (i % 41) * 100 - 2000] {
                    if let Some(solid) = self.voxel(0, [place[0], y, place[1]]) {
                        let expected = world.voxel_at(VoxelCoordinate { face, x, y, z });
                        assert_eq!(solid, expected == Voxel::Solid, "{place:?} {y}");
                    }
                }
            }
        }
    }

    fn at([x, y, z]: [i64; 3]) -> VoxelCoordinate {
        let middle = middle(&World::default());
        let face = Face::of(UP);
        VoxelCoordinate {
            face,
            x: x + middle,
            y,
            z: z + middle,
        }
    }
    fn ground(x: i64, z: i64) -> f64 {
        let VoxelCoordinate { face, x, z, .. } = at([x, 0, z]);
        f64::from(World::default().terrain().height(face, [x, z]))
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
                let is_idle = |fixture: &Fixture| !fixture.streamer.levels[0].is_loading();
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
        fixture.settle(camera, FAR);
        let trees = fixture.streamer.levels[0].visible_trees();
        let below = fixture.middle >> 8;
        let is_below = |([x, _, z], _): &&(SectorPosition, _)| [*x, *z] == [below; 2];
        let sector = trees.iter().find(is_below).unwrap().0;
        let mut version = 0;
        let mut edit = |fixture: &mut Fixture| {
            version += 1;
            fixture.finish(sector, None, SectorContent::Tree(&[version; 4]));
        };

        // The next box lacks nothing but one job that does not end.
        camera[0] += 3.0 * SECTOR_EDGE as f64;
        fixture.frame(camera, FAR);
        let endless = fixture.streamer.levels[0].next_job().unwrap();
        fixture.wait(camera, FAR, |_| endless.weak_count() == 1);
        for _ in 0..3 {
            edit(&mut fixture);
            fixture.frame(camera, FAR);
        }
        // The camera leaves the visible box, but not the next one.
        camera[0] += 12.5 * SECTOR_EDGE as f64;
        for _ in 0..3 {
            edit(&mut fixture);
            fixture.frame(camera, FAR);
            assert_eq!(fixture.streamer.visible(0), None);
        }
        drop(endless);
        for _ in 0..5 {
            fixture.frame(camera, FAR);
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
        assert!(fixture.streamer.levels[0].next().is_none());
        assert!(fixture.streamer.is_loading());
        fixture.frame(camera, 0.0);
        assert!(fixture.streamer.levels[0].next().is_some());
    }

    #[test]
    fn edits_appear_in_visible_boxes_and_free_their_old_sectors() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 6000.0);
        let top = ground(5, 5) as i64;
        for y in top + 20..top + 60 {
            for i in 0..16 {
                let voxel = at([5 + i % 4, y, 5 + i / 4]);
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
        let mut rebuilds = Rebuilds::default();
        let columns = [0, 1].map(|x| SectorColumn { level: 0, x, z: 0 });
        let start = |rebuilds: &mut Rebuilds| {
            // Of the second column, only sectors above sea level are loaded.
            let held = |column: SectorColumn| Some((u64::MAX << column.x, -column.x));
            rebuilds.start(held, |column| (false, column.level, 0))
        };
        rebuilds.add(columns[0], 1 << 63);
        rebuilds.add(columns[0], 1 << 3);
        rebuilds.add(columns[1], 1 << 5 | 1);
        let jobs = start(&mut rebuilds);
        assert_eq!(jobs[0].column, columns[0]);
        assert_eq!((jobs[0].rows, jobs[0].bottom), (1 << 63 | 1 << 3, 0));
        assert_eq!((jobs[1].rows, jobs[1].bottom), (1 << 5, -1));
        assert_eq!(jobs.len(), 2);

        rebuilds.add(columns[0], 1 << 3 | 1 << 4);
        let more = start(&mut rebuilds);
        assert_eq!((more[0].rows, more.len()), (1 << 4, 1));
        assert!(start(&mut rebuilds).is_empty());
        for job in jobs {
            rebuilds.finish(&BuiltColumn {
                map: Map::new(World::default().globe(), UP),
                occupied: 0,
                trees: Vec::new(),
                failed: 0,
                job,
            });
        }
        assert_eq!(start(&mut rebuilds)[0].rows, 1 << 3);
    }

    #[test]
    fn a_sector_never_goes_back_to_before_an_edit() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        camera[0] += 3.0 * SECTOR_EDGE as f64;
        fixture.frame(camera, 0.0);
        let next = fixture.streamer.levels[0].next().unwrap();
        let size = next.size();
        let sector = std::array::from_fn(|i| next.minimum[i] + size[i] - 1);
        let job = fixture.streamer.levels[0].next_job();
        // A job from before the edit finishes after the one that the edit has caused.
        fixture.finish(sector, None, SectorContent::Solid);
        fixture.finish(sector, job, SectorContent::Air);
        fixture.settle(camera, 0.0);
        let [x, y, z] = sector.map(|axis| axis * SECTOR_EDGE as i64);
        let place = [x - fixture.middle, y, z - fixture.middle];
        assert_eq!(fixture.voxel(0, place), Some(true));
    }

    #[test]
    fn a_teleport_loads_the_new_place() {
        let mut fixture = Fixture::new(World::default(), 16);
        fixture.settle([0.0, ground(0, 0), 0.0], 0.0);
        let far = [5.0e7, 4000.0, -3.0e7];
        fixture.settle(far, 0.0);
        fixture.assert_matches_world(far);
    }

    #[test]
    fn no_level_stays_once_the_planet_is_too_far_away_for_its_voxels() {
        let terrain = Terrain::new(DEFAULT_SEED, 300.0);
        let mut fixture = Fixture::new(World::new(terrain), 16);
        let levels = 0..terrain.levels() as usize;
        for (height, are_voxels_visible) in [(20.0, true), (1e5, false), (300.0, true)] {
            let camera = Camera::new(Shape::ROUND, UP, 300.0 + height, 0.0);
            let view = View::new(&camera, terrain.globe(), terrain.range(), 1440);
            fixture.show(view);
            while fixture.streamer.is_loading() {
                std::thread::sleep(Duration::from_millis(1));
                fixture.show(view);
            }
            let streamer = &fixture.streamer;
            assert_eq!(streamer.is_covered(), are_voxels_visible);
            let is_any_visible = levels
                .clone()
                .any(|level| streamer.visible(level).is_some());
            assert_eq!(is_any_visible, are_voxels_visible);
        }
    }

    #[test]
    fn the_way_around_a_corner_shows_every_face_in_its_place() {
        let mut world = World::new(Terrain::new(DEFAULT_SEED, 2000.0));
        // Blocks on the ground of all three faces around the corner where the axes are alike:
        // the lowest voxel of each.
        let edge = 8;
        let blocks: Vec<_> = (0..60)
            .map(|i| {
                let apart = [37, 53, 71].map(|step| 0.06 * f64::from(i * step % 61) / 61.0);
                let (face, column) = world.globe().column(unit(apart.map(|axis| 1.0 + axis)));
                let [x, z] = column.map(|axis| axis / edge * edge);
                let height = world.terrain().height(face, [x, z]) as i64;
                let y = (height / edge + 12) * edge;
                for i in 0..edge.pow(3) {
                    let (x, y, z) = (x + i % edge, y + i / edge % edge, z + i / edge / edge);
                    world.set_voxel(VoxelCoordinate { face, x, y, z }, Voxel::Solid);
                }
                VoxelCoordinate { face, x, y, z }
            })
            .collect();
        let faces: BTreeSet<_> = blocks.iter().map(|block| block.face).collect();
        assert_eq!(faces.len(), 3);
        let mut fixture = Fixture::new(world, 16);
        let (mut changes, mut found) = (0, 0);
        for step in 0..24 {
            // Around the corner where the three axes are alike, a few sectors away.
            let turn = f64::from(step) * std::f64::consts::PI / 12.0;
            let direction = unit([0, 1, 2].map(|axis| {
                let third = f64::from(axis) * std::f64::consts::PI / 1.5;
                1.0 + 0.04 * (turn + third).cos()
            }));
            let before = *fixture.streamer.map();
            let view = View {
                direction,
                distance: 2062.0,
                reach: 6000.0,
                span: *SPANS.start(),
            };
            let start = Instant::now();
            fixture.show(view);
            while fixture.streamer.is_loading() {
                assert!(start.elapsed() < PATIENCE, "waited in vain");
                std::thread::sleep(Duration::from_millis(1));
                fixture.show(view);
            }
            changes += usize::from(before != *fixture.streamer.map());
            let [x, height, z] = fixture.streamer.camera();
            let middle = fixture.middle as f64;
            fixture.assert_matches_world([x - middle, height, z - middle]);
            for (square, tile) in fixture.streamer.map().tiles() {
                for block in blocks.iter().filter(|block| block.face == tile.face()) {
                    let edge = fixture.streamer.terrain().globe().edge;
                    let shown = tile.shown(edge, [block.x, block.z]);
                    let [x, z] = [0, 1].map(|i| square[i] * edge + shown[i] - fixture.middle);
                    for level in 0..3 {
                        let solid = |y: i64| {
                            fixture.voxel(level, [x, block.y + y, z].map(|axis| axis >> level))
                        };
                        found += usize::from(solid(0).is_some());
                        assert!(solid(0) != Some(false) && solid(8) != Some(true), "{level}");
                    }
                }
            }
        }
        assert!(changes >= 6, "{changes}");
        assert!(found > 3000, "{found}");
    }

    #[test]
    fn a_box_that_never_fitted_in_memory_stays_invisible() {
        let mut fixture = Fixture::new(World::default(), 0);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 0.0);
        assert!(fixture.streamer.visible(0).is_none());
        assert!(fixture.streamer.memory.retry.is_some());
    }

    #[test]
    fn boxes_grow_and_shrink_with_the_wanted_span() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        let span = |fixture: &Fixture| fixture.streamer.visible(0).unwrap().span;
        let trees = |fixture: &Fixture| fixture.streamer.levels[0].tree_count();
        fixture.settle(camera, FAR);
        let before = trees(&fixture);
        fixture.span = 44;
        fixture.settle(camera, FAR);
        assert_eq!(span(&fixture), 44);
        assert!(trees(&fixture) > before);
        fixture.assert_matches_world(camera);
        // A slightly smaller span changes nothing, a much smaller one frees memory.
        fixture.span = 40;
        fixture.settle(camera, FAR);
        assert_eq!(span(&fixture), 44);
        fixture.span = SPAN;
        fixture.settle(camera, FAR);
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
        let voxel = at([5, top + 20, 5]);
        assert!(fixture.streamer.set_voxel(voxel, Voxel::Solid));
        fixture.settle(camera, 0.0);
        assert!(!fixture.streamer.rebuilds.postponed.is_empty());
        assert!(fixture.streamer.next_update().unwrap() > LOADING_CHECK);
        assert_eq!(fixture.voxel(0, [5, top + 20, 5]), Some(false));

        for allocation in hoard {
            fixture.streamer.storage.free(allocation);
        }
        fixture.streamer.memory.retry = Some(Instant::now());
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
        let mut fixture = Fixture::new(World::default(), 4);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, FAR);
        // Four blocks hold boxes of 28 sectors, but not of 60.
        assert!(fixture.streamer.memory.retry.is_none());
        fixture.span = 60;
        fixture.wait(camera, FAR, |fixture| {
            fixture.streamer.memory.retry.is_some()
        });
        assert_eq!(fixture.streamer.memory.span, SPAN);
        assert_eq!(fixture.streamer.visible(0).unwrap().span, SPAN);
        fixture.assert_matches_world(camera);

        // Later attempts find the largest box that fits.
        let start = Instant::now();
        while fixture.streamer.next_update() == Some(LOADING_CHECK)
            || fixture.streamer.memory.span == SPAN
        {
            if fixture.streamer.memory.span == SPAN {
                fixture.streamer.memory.retry = Some(Instant::now());
            }
            assert!(start.elapsed() < PATIENCE, "never settled");
            fixture.frame(camera, FAR);
            std::thread::sleep(Duration::from_millis(1));
        }
        let span = fixture.streamer.visible(0).unwrap().span;
        assert!(span > SPAN && span < 60, "{span}");
        assert_eq!(fixture.streamer.memory.span, span);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn the_wait_for_memory_doubles_until_every_box_fits() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        let reach = 6000.0;
        fixture.span = SPAN - 2;
        fixture.settle(camera, reach);
        fixture.span = SPAN;
        for doublings in 1..4 {
            fixture.streamer.memory.retry = Some(Instant::now());
            fixture.wait(camera, reach, |fixture| {
                fixture.streamer.levels[1].next().is_some()
            });
            // The finer level fits, but this one does not.
            let endless = fixture.streamer.levels[1].next_job();
            fixture.wait(camera, reach, |fixture| {
                (fixture.streamer.visible(0)).is_some_and(|visible| visible.span == SPAN)
            });
            fixture.refuse(1);
            drop(endless);
            assert_eq!(
                fixture.streamer.memory.delay,
                MEMORY_RETRY * (1 << doublings)
            );
            fixture.settle(camera, reach);
        }
        fixture.streamer.memory.retry = Some(Instant::now());
        fixture.settle(camera, reach);
        assert_eq!(fixture.streamer.visible(1).unwrap().span, SPAN);
        assert_eq!(fixture.streamer.memory.delay, MEMORY_RETRY);
    }

    #[test]
    fn boxes_follow_the_camera_while_memory_is_full() {
        let mut fixture = Fixture::new(World::default(), 3);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, FAR);
        fixture.streamer.memory.delay = LONGEST_MEMORY_RETRY;
        // More than fits in three blocks.
        fixture.span = 60;
        fixture.settle(camera, FAR);
        for _ in 0..12 {
            camera[0] += 1.5 * SECTOR_EDGE as f64;
            fixture.settle(camera, FAR);
            let visible = fixture.streamer.visible(0).unwrap();
            assert!(visible.is_centred(fixture.in_sectors(camera)));
            assert!(visible.span >= *SPANS.start());
        }
        assert!(fixture.streamer.memory.retry.is_some());
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn a_first_box_follows_the_camera_while_no_wider_one_fits() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        for span in [SPAN, *SPANS.start()] {
            fixture.wait(camera, FAR, |fixture| {
                let next = fixture.streamer.levels[0].next();
                next.is_some_and(|next| next.span == span)
            });
            fixture.refuse(0);
        }
        for _ in 0..12 {
            camera[0] += 1.5 * SECTOR_EDGE as f64;
            fixture.settle(camera, FAR);
            let visible = fixture.streamer.visible(0).unwrap();
            assert!(visible.is_centred(fixture.in_sectors(camera)));
            assert_eq!(visible.span, FIRST_SPAN);
        }
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn the_smallest_box_waits_for_memory_when_it_cannot_move() {
        let mut fixture = Fixture::new(World::default(), 1);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.span = *SPANS.start();
        // Level 0 needs that span to reach this far.
        let reach = 2000.0;
        fixture.settle(camera, reach);
        let before = fixture.streamer.visible(0);
        let _hoard = exhaust(&fixture.streamer.storage);
        fixture.streamer.memory.delay = LONGEST_MEMORY_RETRY;
        camera[0] += 3.0 * SECTOR_EDGE as f64;
        fixture.settle(camera, reach);
        assert_eq!(fixture.streamer.visible(0), before);
        assert!(fixture.streamer.next_update().unwrap() > LOADING_CHECK);

        // Once the camera has left the box, the next one gets its memory.
        camera[0] += 30.0 * SECTOR_EDGE as f64;
        fixture.settle(camera, reach);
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
            let voxel = at([5, y, 5]);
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
