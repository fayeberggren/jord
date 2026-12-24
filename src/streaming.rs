//! Keeps boxes of voxels loaded around the camera, one inside the other.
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
    level::{Contents, Demand, LEVELS, Level, LevelBox, SLACK, SPANS, Update},
    placement::{columns_with, is_shown, is_shown_alike},
    sector::{Scene, SectorColumn},
    storage::{Retired, SectorStorage},
    terrain::Terrain,
    vector::Vector,
    view::View,
    workers::{BuiltColumn, Workers},
    world::{MAXIMUM_EDIT_LEVEL, SECTOR_EDGE, Voxel, VoxelCoordinate, World},
};
use std::{
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

/// How long to wait before asking for more memory again. The wait doubles each time
/// there is still none.
const MEMORY_RETRY: Duration = Duration::from_secs(5);
const LONGEST_MEMORY_RETRY: Duration = Duration::from_secs(320);
/// How much further than the furthest visible ground windows reach, so that they are wide enough
/// for a while when the camera rises.
const SPARE_REACH: f64 = 1.1;
/// Sectors along x and z of the smallest windows: those of levels which are so coarse that this is
/// more than what can be seen, or all if there is no memory for more. The camera is always a whole
/// sector away from their sides.
const LEAST_SPAN: i64 = 6;
/// Sectors of a level that a camera may pass each second for the level to be worth loading. A
/// faster one leaves a window in less than half a second, and takes more work than all others.
const FASTEST: f64 = 32.0;
/// How often to look after what is loading.
const LOADING_CHECK: Duration = Duration::from_millis(10);

/// Frames are counted from one; `completed` never exceeds `submitted`.
#[derive(Clone, Copy, Debug)]
pub struct FrameProgress {
    pub submitted: u64,
    pub completed: u64,
}

/// How wide windows may be in the memory there is.
struct MemoryLimit {
    /// Span asked for last, and the widest one to try.
    wanted: i64,
    span: i64,
    /// Memory has run out, and nothing is asked for until all jobs from before are done and so many
    /// frames have completed, as they may read what narrower windows have dropped.
    is_waiting: bool,
    freed_after: u64,
    /// Not even the narrowest windows fit, until something is dropped.
    is_full: bool,
    /// When to try again after memory ran out, and how long to wait the next time.
    retry: Option<Instant>,
    delay: Duration,
}
impl MemoryLimit {
    /// Whether memory has kept windows narrow and may be tried again.
    fn may_grow(&self) -> bool {
        self.span < self.wanted && self.retry.is_none()
    }
    /// Makes the windows narrower, of which the widest has a span of `widest`, and waits before
    /// more memory is asked for.
    fn run_out(&mut self, widest: i64, frames: FrameProgress) {
        let narrower = self.span.min(widest) - 2;
        (self.is_waiting, self.freed_after) = (true, frames.submitted);
        if narrower >= LEAST_SPAN {
            self.span = narrower;
        } else {
            self.is_full = true;
        }
        if self.retry.is_none() {
            eprintln!("Jord: graphics memory is full; distant terrain gets less detail");
            self.retry = Some(Instant::now() + self.delay);
            self.delay = (self.delay * 2).min(LONGEST_MEMORY_RETRY);
        }
    }
}

pub struct Streamer {
    scene: Arc<RwLock<Scene>>,
    /// The scene's, and the [range](World::range) and [bounds](World::bounds) of its world.
    terrain: Terrain,
    range: [f64; 2],
    bounds: [f64; 2],
    map: Map,
    /// On the map, in full-size voxels: along x and z, and above sea level along y.
    camera: [f64; 3],
    storage: Arc<SectorStorage>,
    workers: Workers,
    levels: [Level; LEVELS],
    /// Whether the visible boxes reach as far as the camera sees.
    is_covered: bool,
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
        let (terrain, range, bounds) = (world.terrain(), world.range(), world.bounds());
        let map = Map::new(terrain.globe(), [0.0, 1.0, 0.0]);
        let scene = Arc::new(RwLock::new(Scene { world, map }));
        let storage = Arc::new(storage);
        Ok(Self {
            workers: Workers::new(workers, &scene, &storage, notify)?,
            scene,
            terrain,
            range,
            bounds,
            map,
            camera: [0.0; 3],
            storage,
            levels: std::array::from_fn(Level::new),
            is_covered: false,
            retired: Retired::default(),
            memory: MemoryLimit {
                wanted: 0,
                span: *SPANS.end(),
                is_waiting: false,
                freed_after: 0,
                is_full: false,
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
        // What frames in flight still read makes room as soon as they are done.
        let has_room = !self.memory.is_full || !self.retired.is_empty();
        self.memory.may_grow()
            || (self.levels.iter()).any(|level| level.has_jobs() || has_room && level.is_loading())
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
    /// [`World::set_voxel`], and O(levels).
    pub fn set_voxel(&mut self, p: VoxelCoordinate, value: Voxel) -> bool {
        let mut scene = self.scene.write().unwrap();
        let changed = scene.world.set_voxel(p, value);
        (self.range, self.bounds) = (scene.world.range(), scene.world.bounds());
        drop(scene);
        if changed {
            let globe = self.terrain.globe();
            for level in 0..self.terrain.levels().min(MAXIMUM_EDIT_LEVEL + 1) {
                let y = (p.y >> level).div_euclid(SECTOR_EDGE as i64);
                for column in columns_with(globe, &self.map, p.face, [p.x, p.z], level) {
                    self.levels[level as usize].outdate([column.x, y, column.z]);
                }
            }
        }
        changed
    }

    /// Moves the map along with a direction from the planet's centre. The squares that show
    /// something else now than `before` are out of the camera's sight, but may come into it
    /// soon. O(1), and O(SLOTS^2) for each level if there are any.
    fn follow(&mut self, direction: Vector) -> [f64; 2] {
        let globe = self.terrain.globe();
        let before = self.map;
        let place = self.map.follow(globe, direction);
        if self.map == before {
            return place;
        }
        self.scene.write().unwrap().map = self.map;
        let is_new = |square| before.tile(square).is_none();
        let new = self.map.tiles().filter(|(square, _)| is_new(*square));
        let squares: Vec<_> = (before.tiles())
            .filter(|(square, tile)| self.map.tile(*square) != Some(*tile))
            .chain(new)
            .map(|(square, _)| square)
            .collect();
        for (level, state) in (0..self.terrain.levels()).zip(&mut self.levels) {
            let edge = globe.edge >> level;
            for square in &squares {
                let [first, last] = [0, edge - 1].map(|inside| {
                    square.map(|axis| (axis * edge + inside).div_euclid(SECTOR_EDGE as i64))
                });
                state.outdate_columns(first, last);
            }
        }
        place
    }

    /// Advances streaming without blocking.
    /// O(finished and freed sectors * log of these), and what [`Level::update`] takes for each
    /// level that changes.
    pub fn update(&mut self, view: View, frames: FrameProgress) -> Update {
        let mut update = Update::default();
        let [x, z] = self.follow(view.direction);
        let globe = self.terrain.globe();
        let camera = [x, globe.height(view.distance), z];
        let finest = view.finest(globe.distance(self.range[1]));
        self.camera = camera;
        if (self.retired).advance(frames.submitted, frames.completed, &self.storage) {
            self.memory.is_full = false;
        }
        let mut has_run_out = false;
        while let Some(built) = self.workers.finished() {
            has_run_out |= self.accept(built, &mut update);
        }
        let is_loading = self.levels.iter().any(Level::is_loading);
        let has_jobs = self.levels.iter().any(Level::has_jobs);
        let memory = &mut self.memory;
        memory.wanted = view.span;
        // Jobs from before the windows became narrower do not count.
        let has_run_out = has_run_out && !memory.is_waiting;
        memory.is_waiting &= has_jobs || frames.completed < memory.freed_after;
        if has_run_out {
            let windows = self.levels.iter().filter_map(Level::window);
            let widest = windows.map(|window| window.size[0]).max();
            memory.run_out(widest.unwrap_or(0), frames);
            for level in &mut self.levels {
                level.recall(&self.workers);
            }
        } else if (memory.retry.take_if(|retry| *retry <= Instant::now())).is_some() {
            memory.is_full = false;
        } else if memory.may_grow() && !is_loading {
            // Step by step, so that running out again costs little.
            memory.span += 2;
        }
        let limit = memory.span;
        let may_ask = !memory.is_full && !memory.is_waiting;

        self.is_covered = false;
        for (index, level) in (0..self.terrain.levels()).zip(&mut self.levels) {
            let scale = SECTOR_EDGE as f64 * f64::from(1u32 << index);
            // No further than to behind the horizon.
            let furthest = 2 * (SPARE_REACH * view.reach / scale + SLACK).ceil() as i64;
            // One that the camera has just risen above may soon be needed again.
            let is_needed = index >= finest || index + 1 == finest && level.window().is_some();
            let demand = Demand {
                camera: camera.map(|axis| axis / scale),
                span: is_needed.then(|| furthest.min(view.span).max(LEAST_SPAN)),
                limit,
                is_passing: view.speed > FASTEST * scale,
            };
            // Leaves at the surface matter to sectors beside it as well.
            let margin = f64::from(4u32 << index);
            let open = [
                ((self.bounds[0] - margin) / scale).floor() as i64,
                ((self.bounds[1] + margin) / scale).ceil() as i64,
            ];
            let (map, workers) = (&self.map, may_ask.then_some(&self.workers));
            let open = |[x, z]: [i64; 2]| {
                let column = SectorColumn { level: index, x, z };
                // Beside the map, there is nothing at all.
                match is_shown(globe, map, column) {
                    [_, true] => open,
                    [true, false] => [i64::MIN, open[1]],
                    [false, false] => [i64::MIN; 2],
                }
            };
            update.changed |= level.update(demand, open, workers, &mut self.retired);
            self.is_covered |= (level.visible())
                .is_some_and(|visible| visible.reach(demand.camera) * scale >= view.reach);
        }
        if self.memory.retry.is_none() && !self.is_loading() {
            self.memory.delay = MEMORY_RETRY;
        }
        update
    }

    /// Takes in a finished job. Returns whether there was no memory for some of it.
    /// O(sectors * log patches).
    fn accept(&mut self, built: BuiltColumn, update: &mut Update) -> bool {
        let level = &mut self.levels[built.job.column.level as usize];
        let maps = [&built.map, &self.map];
        if maps[0] != maps[1] && !is_shown_alike(self.terrain.globe(), maps, built.job.column) {
            // The map has changed since the job began, so it has to be done again.
            level.discard(built, &mut self.retired);
            return false;
        }
        let has_failed = built.failed != 0;
        level.store(built, &mut self.retired, update);
        has_failed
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
        storage::tests::{exhaust, host_storage, read},
        terrain::{DEFAULT_SEED, solid_top},
        torus::slot,
        tree::tree_voxel,
        vector::unit,
        workers::{ColumnJob, Priority, Tree},
    };
    use std::collections::{BTreeSet, VecDeque};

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
        speed: f64,
        /// Where the middle of the face is on the map.
        middle: i64,
    }
    impl Fixture {
        fn new(world: World, blocks: usize) -> Self {
            Self::with_workers(world, blocks, 4)
        }
        fn with_workers(world: World, blocks: usize, workers: usize) -> Self {
            Self {
                middle: middle(&world),
                streamer: Streamer::new(world, host_storage(blocks), workers, || {}).unwrap(),
                table: vec![TableEntry::default(); TABLE_ENTRIES],
                update: Update::default(),
                in_flight: VecDeque::new(),
                frames: FrameProgress {
                    submitted: 0,
                    completed: 0,
                },
                span: SPAN,
                speed: 0.0,
            }
        }
        /// Builds what comes first, up to so many jobs.
        fn build(&mut self, jobs: usize) {
            let streamer = &mut self.streamer;
            let built = (streamer.workers).build(jobs, &streamer.scene, &streamer.storage);
            for built in built {
                streamer.accept(built, &mut self.update);
            }
        }
        fn frame(&mut self, [x, height, z]: [f64; 3], reach: f64) {
            let globe = self.streamer.terrain().globe();
            self.show(View {
                direction: globe.direction(Face::of(UP).tile(), [x, z]),
                distance: globe.distance(height),
                reach,
                span: self.span,
                speed: self.speed,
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
        /// Hands in a finished job for one sector of level 0.
        fn finish(&mut self, [x, y, z]: SectorPosition, content: SectorContent) {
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
                    priority: Priority::new(0, [x, z], [0.0; 3]),
                    column: SectorColumn { level: 0, x, z },
                    bottom: y,
                    rows: 1 << row,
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
        fixture.settle(camera, FAR);
        for change in 0..10 {
            fixture.span = [28, 40][change % 2];
            camera[0] += 3.0 * SECTOR_EDGE as f64;
            fixture.wait(camera, FAR, |fixture| {
                let visible = fixture.streamer.visible(0).unwrap();
                visible.is_centred(fixture.in_sectors(camera)) && visible.size[0] == fixture.span
            });
        }
    }

    #[test]
    fn an_edited_sector_stays_right_while_the_window_moves() {
        let mut fixture = Fixture::new(World::default(), 16);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, FAR);
        let trees = fixture.streamer.levels[0].visible_trees();
        let below = fixture.middle >> 8;
        let is_below = |([x, _, z], _): &&(SectorPosition, _)| [*x, *z] == [below; 2];
        let sector = trees.iter().find(is_below).unwrap().0;
        for version in 0..40 {
            fixture.finish(sector, SectorContent::Tree(&[version; 4]));
            camera[0] += 0.25 * SECTOR_EDGE as f64;
            fixture.frame(camera, FAR);
            assert!(fixture.streamer.visible(0).is_some());
        }
    }

    #[test]
    fn boxes_keep_up_with_a_camera_that_never_stops() {
        // Without threads, so that it does not matter what else the computer is doing.
        let mut fixture = Fixture::with_workers(World::default(), 16, 0);
        let height = ground(0, 0) + 1600.0;
        let reach = 100_000.0;
        fixture.frame([0.0, height, 0.0], reach);
        while fixture.streamer.is_loading() {
            fixture.build(1000);
            fixture.frame([0.0, height, 0.0], reach);
        }
        fixture.speed = 1600.0;
        for step in 0..180 {
            // As far each second as it is high above the ground, for 60 images per second.
            let camera = [1600.0 / 60.0 * f64::from(step), height, 0.0];
            fixture.frame(camera, reach);
            // What a single thread builds until the next one.
            fixture.build(30);
            for level in 0..9 {
                let scale = f64::from(256u32 << level);
                let middle = fixture.middle as f64;
                let place = [camera[0] + middle, camera[1], middle].map(|axis| axis / scale);
                let window = fixture.streamer.levels[level].window().unwrap();
                let visible = fixture.streamer.visible(level).unwrap();
                let [reach, most] = [visible, window].map(|bounds| bounds.reach(place));
                assert!(reach > most - 1.5, "{step} {level}: {reach} of {most}");
            }
        }
    }

    #[test]
    fn a_level_that_the_camera_only_passes_waits_until_it_is_slower() {
        let mut fixture = Fixture::with_workers(World::default(), 16, 0);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.speed = 1.5 * FASTEST * 256.0;
        for _ in 0..200 {
            fixture.frame(camera, FAR);
            fixture.build(100);
        }
        assert!(fixture.streamer.visible(0).is_none());
        assert!(fixture.streamer.visible(1).is_some());
        assert!(fixture.streamer.is_loading());
        fixture.speed = 0.0;
        while fixture.streamer.is_loading() {
            fixture.frame(camera, FAR);
            fixture.build(100);
        }
        assert_eq!(fixture.streamer.visible(0).unwrap().size[0], SPAN);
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
            let camera = Camera::new(UP, 300.0 + height, 0.0);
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
                speed: 0.0,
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
        let span = |fixture: &Fixture| fixture.streamer.visible(0).unwrap().size[0];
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
    fn edits_without_memory_take_it_from_the_border_of_the_windows() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        // Several levels are as wide as they may be, and have something to give.
        let reach = 4.0 * FAR;
        fixture.settle(camera, reach);
        let hoard = exhaust(&fixture.streamer.storage);
        let top = ground(5, 5) as i64;
        assert!((fixture.streamer).set_voxel(at([5, top + 20, 5]), Voxel::Solid));
        fixture.settle(camera, reach);
        assert_eq!(fixture.voxel(0, [5, top + 20, 5]), Some(true));
        assert_eq!(fixture.streamer.visible(0).unwrap().size[0], SPAN - 2);
        fixture.assert_matches_world(camera);

        // Windows that are as narrow as they may be have nothing to give.
        fixture.streamer.memory.span = LEAST_SPAN;
        fixture.settle(camera, reach);
        fixture.frame(camera, reach);
        let more = exhaust(&fixture.streamer.storage);
        for i in 0..200 {
            let place = at([5 + i % 10, top + 40 + 2 * (i / 100), 5 + i / 10 % 10]);
            assert!(fixture.streamer.set_voxel(place, Voxel::Solid));
        }
        fixture.settle(camera, reach);
        assert!(fixture.streamer.memory.is_full);
        assert!(fixture.streamer.next_update().unwrap() > LOADING_CHECK);
        assert_eq!(fixture.voxel(0, [5, top + 40, 5]), Some(false));
        for allocation in hoard.into_iter().chain(more) {
            fixture.streamer.storage.free(allocation);
        }
        fixture.streamer.memory.retry = Some(Instant::now());
        fixture.settle(camera, reach);
        assert_eq!(fixture.voxel(0, [5, top + 40, 5]), Some(true));
        assert_eq!(fixture.streamer.next_update(), None);
        assert_eq!(fixture.streamer.memory.delay, MEMORY_RETRY);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn coarse_levels_reach_only_as_far_as_the_camera_sees() {
        let mut fixture = Fixture::new(World::default(), 16);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, 12.0 * SECTOR_EDGE as f64);
        let spans = [0, 1, 2, 3, 13].map(|level| fixture.streamer.visible(level).unwrap().size[0]);
        assert_eq!(spans, [SPAN, 16, 10, LEAST_SPAN, LEAST_SPAN]);
        assert!(fixture.streamer.is_covered());
    }

    #[test]
    fn full_memory_costs_detail_instead_of_terrain() {
        let mut fixture = Fixture::new(World::default(), 6);
        let camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, FAR);
        // Six blocks hold boxes of 28 sectors, but not of 60.
        assert!(fixture.streamer.memory.retry.is_none());
        fixture.span = 60;
        fixture.settle(camera, FAR);
        assert!(fixture.streamer.memory.retry.is_some());
        let span = fixture.streamer.visible(0).unwrap().size[0];
        assert!(span > SPAN && span < 60, "{span}");
        assert_eq!(fixture.streamer.memory.span, span);
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn windows_get_narrower_step_by_step_and_the_wait_for_memory_doubles() {
        let mut memory = Fixture::new(World::default(), 0).streamer.memory;
        let frames = FrameProgress {
            submitted: 5,
            completed: 3,
        };
        memory.run_out(10, frames);
        assert_eq!((memory.span, memory.delay), (8, 2 * MEMORY_RETRY));
        assert!(memory.is_waiting && memory.freed_after == 5);
        memory.run_out(8, frames);
        assert_eq!((memory.span, memory.is_full), (6, false));
        memory.run_out(6, frames);
        assert_eq!((memory.span, memory.is_full), (6, true));
        assert_eq!(memory.delay, 2 * MEMORY_RETRY);
        memory.retry = None;
        memory.run_out(6, frames);
        assert_eq!(memory.delay, 4 * MEMORY_RETRY);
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
            assert!(visible.size[0] > SPAN / 2);
        }
        assert!(fixture.streamer.memory.retry.is_some());
        fixture.assert_matches_world(camera);
    }

    #[test]
    fn boxes_go_on_with_the_memory_that_they_leave_behind() {
        let mut fixture = Fixture::new(World::default(), 8);
        let mut camera = [0.0, ground(0, 0), 0.0];
        fixture.settle(camera, FAR);
        let _hoard = exhaust(&fixture.streamer.storage);
        fixture.streamer.memory.delay = LONGEST_MEMORY_RETRY;
        for _ in 0..30 {
            camera[0] += 1.5 * SECTOR_EDGE as f64;
            fixture.settle(camera, FAR);
            let visible = fixture.streamer.visible(0).unwrap();
            assert!(visible.is_centred(fixture.in_sectors(camera)));
        }
        let width = fixture.streamer.visible(0).unwrap().size[0];
        assert!(width > SPAN / 2, "{width}");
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
