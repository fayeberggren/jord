//! Keeps the ground around the camera loaded.
//!
//! A [`Cut`] chooses which columns of sectors there should be, [`Workers`] build them, and
//! [`Streamer::update`] takes them in and decides how much memory they may have.
//!
//! Each frame holds the addresses of the columns that it shows, so nothing changes under one that
//! the graphics card has yet to draw. The memory of a dropped column is free once those frames
//! have finished.

use crate::{
    cut::{Cut, Demand, LEVELS, Stored},
    globe::Map,
    openness::{LevelBox, NEEDED, SectorPosition},
    placement::{pieces, sectors_with},
    sector::SectorColumn,
    storage::{Retired, SectorStorage},
    terrain::Terrain,
    vector::length,
    view::View,
    workers::{Built, Workers},
    world::{
        CHUNK_EDGE, ChunkPosition, MAXIMUM_EDIT_LEVEL, SECTOR_EDGE, Voxel, VoxelCoordinate, World,
    },
};
use std::{
    collections::BTreeSet,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

/// How often to choose anew what is shown at most. Even the fastest camera gets no closer to
/// anything in this time than a small part of the way.
const CHOICE_PACE: Duration = Duration::from_millis(8);
/// Jobs that wait for a worker. All others would change before one gets to them.
const WAITING: usize = 128;
/// How long to wait before asking for more memory again. The wait doubles each time
/// there is still none.
const MEMORY_RETRY: Duration = Duration::from_secs(5);
const LONGEST_MEMORY_RETRY: Duration = Duration::from_secs(320);
/// How much closer to the camera coarser voxels begin each time that memory runs out, and how much
/// closer they may at most.
const CLOSER: f64 = 0.9;
const CLOSEST: f64 = 0.05;
/// How often to look after what is loading.
const LOADING_CHECK: Duration = Duration::from_millis(10);

/// Frames are counted from one; `completed` never exceeds `submitted`.
#[derive(Clone, Copy, Debug)]
pub struct FrameProgress {
    pub submitted: u64,
    pub completed: u64,
}

/// What a new frame has to take in.
#[derive(Default)]
pub struct Update {
    /// Levels and positions on the map of sectors that hold something else now.
    pub replaced: Vec<(usize, SectorPosition)>,
    /// Something visible changed, so that the last image is no longer right.
    pub changed: bool,
}
impl Update {
    /// Adds what came later. O(later changes).
    pub fn merge(&mut self, later: Self) {
        self.replaced.extend(later.replaced);
        self.changed |= later.changed;
    }
}

/// How much detail there is memory for.
struct MemoryLimit {
    /// Of how far each level should reach.
    share: f64,
    /// Memory has run out, and nothing is asked for until all jobs from before are done and so many
    /// frames have completed, as they may read what has been dropped.
    is_waiting: bool,
    freed_after: u64,
    /// Not even the least detail fits, until something is dropped.
    is_full: bool,
    /// When to try again after memory ran out, and how long to wait the next time.
    retry: Option<Instant>,
    delay: Duration,
}
impl MemoryLimit {
    /// Whether memory has cost detail and may be tried again.
    fn may_grow(&self) -> bool {
        self.share < 1.0 && self.retry.is_none()
    }
    /// Whether there may be room for what is missing.
    fn may_ask(&self) -> bool {
        !self.is_full && !self.is_waiting
    }
    /// Asks for less detail, and waits before more memory is asked for.
    fn run_out(&mut self, frames: FrameProgress) {
        (self.is_waiting, self.freed_after) = (true, frames.submitted);
        if self.share > CLOSEST {
            self.share = (self.share * CLOSER).max(CLOSEST);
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
    world: Arc<RwLock<World>>,
    /// The world's, and its [range](World::range).
    terrain: Terrain,
    range: [f64; 2],
    /// The chunks with edits that nothing knows of yet.
    edited: BTreeSet<ChunkPosition>,
    map: Map,
    /// On the map, in full-size voxels: along x and z, and above sea level along y.
    camera: [f64; 3],
    storage: Arc<SectorStorage>,
    workers: Workers,
    cut: Cut,
    /// When it was last chosen what is shown, and for which view. `None` once that is no longer
    /// right.
    chosen: Option<Instant>,
    view: Option<View>,
    /// Whether that was allowed to ask for what is missing.
    has_asked: bool,
    /// For each level, the sectors on the map around the camera, and which of those are loaded.
    boxes: [([i64; 2], Option<LevelBox>); LEVELS],
    boxed: Option<Map>,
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
        let (terrain, range, cut) = (world.terrain(), world.range(), Cut::new(&world));
        let world = Arc::new(RwLock::new(world));
        let storage = Arc::new(storage);
        Ok(Self {
            workers: Workers::new(workers, &world, &storage, notify)?,
            world,
            terrain,
            range,
            edited: BTreeSet::new(),
            map: Map::new(terrain.globe(), [0.0, 1.0, 0.0]),
            camera: [0.0; 3],
            storage,
            cut,
            chosen: None,
            view: None,
            has_asked: false,
            boxes: [([0; 2], None); LEVELS],
            boxed: None,
            retired: Retired::default(),
            memory: MemoryLimit {
                share: 1.0,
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
    /// The columns that are loaded and shown.
    pub fn cut(&self) -> &Cut {
        &self.cut
    }
    /// A box of sectors on the map around the camera's that are all loaded.
    pub fn loaded(&self, level: usize) -> Option<LevelBox> {
        self.boxes[level].1
    }
    /// Whether voxels show all ground that the camera can see.
    pub fn is_covered(&self) -> bool {
        self.cut.choice().is_covered
    }
    /// Whether more will appear without a change of the view.
    pub fn is_loading(&self) -> bool {
        // What frames in flight still read makes room as soon as they are done.
        let has_room = !self.memory.is_full || !self.retired.is_empty();
        self.view.is_none()
            || !self.edited.is_empty()
            || self.memory.may_grow()
            || self.workers.is_busy()
            || has_room && !self.cut.choice().wanted.is_empty()
    }
    /// How soon [`Self::update`] should run again even if the view stays the same;
    /// `None` when everything that should be visible is.
    pub fn next_update(&self) -> Option<Duration> {
        if self.is_loading() {
            return Some(LOADING_CHECK);
        }
        (self.memory.retry).map(|retry| retry.saturating_duration_since(Instant::now()))
    }

    /// Changes one voxel; the affected columns are rebuilt in the background. The cost of
    /// [`World::set_voxel`].
    pub fn set_voxel(&mut self, p: VoxelCoordinate, value: Voxel) -> bool {
        let changed = self.world.write().unwrap().set_voxel(p, value);
        if changed {
            self.edited.insert(p.chunk());
        }
        changed
    }

    /// Passes on what has been edited since the last time. O(levels * log columns) for each chunk.
    fn take_edits(&mut self) {
        if self.edited.is_empty() {
            return;
        }
        self.range = self.world.read().unwrap().range();
        self.view = None;
        let globe = self.terrain.globe();
        for chunk in std::mem::take(&mut self.edited) {
            self.cut.widen(chunk);
            let p = chunk.lowest_voxel();
            for level in 0..self.terrain.levels().min(MAXIMUM_EDIT_LEVEL + 1) {
                // Chunks right beside one with edits may be seen because of these, so they matter
                // to the columns beside this one as well.
                let edge = (CHUNK_EDGE as i64) << level;
                let [x, z] = [p.x, p.z].map(|axis| axis.div_euclid(edge) * edge);
                let around = [[x, z], [x - 1, z], [x + edge, z], [x, z - 1], [x, z + edge]];
                let columns: BTreeSet<_> = around
                    .map(|column| {
                        let (face, [x, z]) = globe.beside(p.face, column);
                        Cut::column(VoxelCoordinate { face, x, y: p.y, z }, level)
                    })
                    .into();
                let y = (p.y >> level).div_euclid(SECTOR_EDGE as i64);
                for column in columns {
                    self.cut.outdate(column, y);
                }
            }
        }
    }

    /// Advances streaming without blocking.
    /// O(finished and freed columns * log of these), what [`Cut::choose`] takes every few
    /// milliseconds, O(levels * log columns) for each chunk with new edits, and O(NEEDED^2) for each
    /// level that has changed.
    pub fn update(&mut self, view: View, frames: FrameProgress) -> Update {
        self.take_edits();
        let mut update = Update::default();
        let globe = self.terrain.globe();
        let distance = length(view.place);
        let [x, z] = (self.map).follow(globe, view.place.map(|axis| axis / distance));
        self.camera = [x, globe.height(distance), z];
        let before = self.cut.version();

        if (self.retired).advance(frames.submitted, frames.completed, &self.storage) {
            self.memory.is_full = false;
        }
        let mut has_run_out = false;
        while let Some(built) = self.workers.finished() {
            has_run_out |= !self.accept(built, &mut update);
        }
        self.limit(has_run_out, frames);
        if !self.has_asked && self.memory.may_ask() {
            self.view = None;
        }
        let now = Instant::now();
        let is_due = (self.chosen).is_none_or(|chosen| now - chosen >= CHOICE_PACE);
        if self.view != Some(view) && is_due {
            self.choose(view, now);
        }
        self.retired.extend(self.cut.dropped());
        self.find_boxes();
        update.changed = self.cut.version() != before;
        update
    }

    /// Takes in a finished job. Returns whether there was memory for it. O(log columns), and
    /// O(sectors on the map) for each height with edits.
    fn accept(&mut self, built: Built, update: &mut Update) -> bool {
        let Built {
            column,
            version,
            extent,
            allocation,
        } = built;
        self.view = None;
        let Some(allocation) = allocation else {
            return false;
        };
        let stored = Stored {
            version,
            allocation,
            extent,
        };
        let outdated = self.cut.store(column, stored);
        if !outdated.is_empty() {
            let sectors = sectors_with(self.terrain.globe(), &self.map, column);
            let level = column.level as usize;
            for [x, z] in sectors {
                (update.replaced).extend(outdated.iter().map(|y| (level, [x, *y, z])));
            }
        }
        true
    }

    /// Decides how much detail there is memory for.
    fn limit(&mut self, has_run_out: bool, frames: FrameProgress) {
        let is_loading = !self.cut.choice().wanted.is_empty() || self.workers.is_busy();
        let memory = &mut self.memory;
        // Jobs from before there was less detail do not count.
        let has_run_out = has_run_out && !memory.is_waiting;
        memory.is_waiting &= self.workers.is_busy() || frames.completed < memory.freed_after;
        let share = memory.share;
        if has_run_out {
            memory.run_out(frames);
            self.workers.replace([].into_iter());
        } else if (memory.retry.take_if(|retry| *retry <= Instant::now())).is_some() {
            memory.is_full = false;
        } else if memory.may_grow() && !is_loading {
            // Step by step, so that running out again costs little.
            memory.share = (memory.share / CLOSER).min(1.0);
        }
        if memory.share != share {
            self.view = None;
        }
        if self.memory.retry.is_none() && !self.is_loading() {
            self.memory.delay = MEMORY_RETRY;
        }
    }

    /// Chooses what is shown, and asks for what is missing. The cost of [`Cut::choose`].
    fn choose(&mut self, view: View, now: Instant) {
        let memory = &self.memory;
        let demand = Demand {
            view,
            now,
            quality: memory.share,
            is_patient: memory.share == 1.0 && memory.retry.is_none(),
        };
        self.cut.choose(demand, self.range);
        (self.chosen, self.view) = (Some(now), Some(view));
        self.has_asked = memory.may_ask();
        let mut jobs = if self.has_asked {
            self.cut.choice().wanted.clone()
        } else {
            Vec::new()
        };
        if jobs.len() > WAITING {
            jobs.select_nth_unstable_by(WAITING, |a, b| b.priority.total_cmp(&a.priority));
            jobs.truncate(WAITING);
        }
        self.workers.replace(jobs.into_iter());
    }

    /// Finds out how much is loaded around the camera on the map. O(NEEDED^2) for each level that
    /// has changed or whose sectors the camera has moved across.
    fn find_boxes(&mut self) {
        let globe = self.terrain.globe();
        let mut changed = self.cut.changed();
        if self.boxed.replace(self.map) != Some(self.map) {
            changed = !0;
        }
        for (index, (middle, found)) in (0..self.terrain.levels()).zip(&mut self.boxes) {
            let edge = SECTOR_EDGE as f64 * f64::from(1u32 << index);
            let camera = [self.camera[0], self.camera[2]].map(|axis| (axis / edge).floor() as i64);
            if changed >> index & 1 == 0 && *middle == camera {
                continue;
            }
            *middle = camera;
            let is_loaded = |[x, z]: [i64; 2]| {
                (pieces(globe, &self.map, index, [camera[0] + x, camera[1] + z]).iter()).all(
                    |piece| {
                        let [x, z] = piece.block.position;
                        self.cut.is_loaded(SectorColumn {
                            face: piece.block.face,
                            level: index,
                            x,
                            z,
                        })
                    },
                )
            };
            let is_ring_loaded = |ring: &i64| {
                (-ring..=*ring).all(|i| {
                    [[i, -ring], [i, *ring], [-ring, i], [*ring, i]]
                        .into_iter()
                        .all(is_loaded)
                })
            };
            let rings = (0..=NEEDED).take_while(is_ring_loaded).count() as i64;
            // Columns hold everything above each other, however high that is.
            const HEIGHTS: i64 = 1 << 40;
            *found = (rings > 0).then(|| LevelBox {
                minimum: [camera[0] + 1 - rings, -HEIGHTS, camera[1] + 1 - rings],
                size: [2 * rings - 1, 2 * HEIGHTS, 2 * rings - 1],
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        camera::Camera,
        column::{Extent, POSE_WORDS, row_at},
        storage::tests::{exhaust, host_storage, read},
        terrain::{DEFAULT_SEED, solid_top},
        tree::tree_voxel,
        vector::{Vector, sum, unit},
        world::VOXEL_EDGE,
    };
    use std::collections::VecDeque;

    /// After which something waits for what never comes, however busy the computer is.
    const PATIENCE: Duration = Duration::from_secs(120);
    const RADIUS: f64 = 12_000.0;
    /// A place on it, far from the edges of the cube.
    const START: Vector = [0.2, 1.0, -0.1];
    fn small() -> World {
        World::new(Terrain::new(DEFAULT_SEED, RADIUS))
    }

    /// A frame that the graphics card has yet to draw. It may get to it at any time until the
    /// frame counts as completed.
    struct Frame {
        /// The address and the words of every column that it may look at.
        columns: Vec<(u64, Vec<u64>)>,
    }
    struct Fixture {
        streamer: Streamer,
        in_flight: VecDeque<Frame>,
        frames: FrameProgress,
        speed: f64,
        replaced: Vec<(usize, SectorPosition)>,
    }
    impl Fixture {
        fn new(world: World, blocks: usize) -> Self {
            Self::with_workers(world, blocks, 3)
        }
        fn with_workers(world: World, blocks: usize, workers: usize) -> Self {
            Self {
                streamer: Streamer::new(world, host_storage(blocks), workers, || {}).unwrap(),
                in_flight: VecDeque::new(),
                frames: FrameProgress {
                    submitted: 0,
                    completed: 0,
                },
                speed: 0.0,
                replaced: Vec::new(),
            }
        }
        /// Builds what comes first, up to so many jobs.
        fn build(&mut self, jobs: usize) {
            let streamer = &mut self.streamer;
            let built = (streamer.workers).build(jobs, &streamer.world, &streamer.storage);
            let mut update = Update::default();
            for built in built {
                streamer.accept(built, &mut update);
            }
        }
        /// A camera so many metres above the ground.
        fn above(&self, direction: Vector, metres: f64) -> Camera {
            let direction = unit(direction);
            let terrain = self.streamer.terrain();
            let (face, column) = terrain.globe().column(direction);
            let ground = f64::from(terrain.height(face, column));
            Camera::new(direction, terrain.globe().distance(ground) + metres, 0.0)
        }
        fn view(&self, camera: &Camera) -> View {
            let mut view = View::new(camera, [640, 360]);
            view.speed = self.speed / VOXEL_EDGE;
            view
        }
        /// Submits one frame, with one more still in flight.
        fn frame(&mut self, camera: &Camera) {
            let view = self.view(camera);
            // No choice waits for time to pass here.
            self.streamer.chosen = None;
            let update = self.streamer.update(view, self.frames);
            self.replaced.extend(update.replaced);
            let cut = self.streamer.cut();
            let columns = (cut.shown().chain(cut.others()))
                .map(|(_, stored)| {
                    let address = stored.allocation.address();
                    let Extent {
                        first_pose, poses, ..
                    } = stored.extent;
                    let words = first_pose as usize + poses as usize * POSE_WORDS;
                    (address, read(address, words.min(40)).to_vec())
                })
                .collect();
            self.in_flight.push_back(Frame { columns });
            self.frames.submitted += 1;
            if self.in_flight.len() > 2 {
                self.complete_frame();
            }
        }
        /// Draws the oldest frame as late as possible, and checks that it still finds what was
        /// there when it was submitted.
        fn complete_frame(&mut self) {
            let frame = self.in_flight.pop_front().unwrap();
            for (address, words) in &frame.columns {
                assert_eq!(read(*address, words.len()), words, "column {address}");
            }
            self.frames.completed += 1;
        }
        /// Submits frames until something has happened.
        fn wait(&mut self, camera: &Camera, is_done: impl Fn(&Self) -> bool) {
            let start = Instant::now();
            while !is_done(self) {
                assert!(start.elapsed() < PATIENCE, "waited in vain");
                self.frame(camera);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        /// Waits until everything is loaded and every frame drawn.
        fn settle(&mut self, camera: &Camera) {
            self.frame(camera);
            self.wait(camera, |fixture| !fixture.streamer.is_loading());
            while !self.in_flight.is_empty() {
                self.complete_frame();
            }
        }
        /// Waits until what is no longer needed is gone as well.
        fn rest(&mut self, camera: &Camera) {
            self.settle(camera);
            std::thread::sleep(crate::cut::PATIENCE);
            self.streamer.view = None;
            self.settle(camera);
            // What the last frames read is free from the next one on.
            self.frame(camera);
            assert!(self.streamer.retired.is_empty());
        }
        /// The level that is shown at a place, and whether there is ground in the cell around it, as the
        /// shaders find it.
        fn cell(&self, p: VoxelCoordinate) -> Option<(u32, bool)> {
            let (column, stored) = self.streamer.cut().shown_at(p.face, [p.x, p.z])?;
            let words = read(stored.allocation.address(), 1 << 17);
            let cell = [p.x, p.y, p.z].map(|axis| axis >> column.level);
            let is_solid = match row_at(words, cell[1] >> 8) {
                Ok(tree) => tree_voxel(tree, cell.map(|axis| (axis & 255) as usize)),
                Err(is_solid) => is_solid,
            };
            Some((column.level, is_solid))
        }
        /// Checks that there is ground wherever the camera can see some, and that it is the world's.
        /// Returns how many places showed full-size voxels.
        fn assert_right(&self, camera: &Camera) -> usize {
            let world = self.streamer.world.read().unwrap();
            let terrain = world.terrain();
            let globe = terrain.globe();
            let distance = length(camera.position);
            let sight = crate::view::Sight::from(globe, self.streamer.range(), distance).angle;
            let mut full_size = 0;
            for i in 0..300 {
                // Closer places more often, in all directions.
                let away = sight * (0.5f64.powf(f64::from(i % 60) / 6.0));
                let (sine, cosine) = (f64::from(i) * 2.4).sin_cos();
                let up = unit(camera.position);
                let side = sum([(sine, camera.right()), (cosine, camera.above)]);
                let side = sum([(1.0, side), (cosine, camera.ahead)]);
                let direction = unit(sum([(1.0, up), (away.tan().min(3.0), unit(side))]));
                let (face, [x, z]) = globe.column(direction);
                let top = i64::from(solid_top(terrain.height(face, [x, z]), 0));
                let at = |y| VoxelCoordinate { face, x, y, z };
                let (level, _) = self.cell(at(top)).expect("a hole in the ground");
                if level == 0 {
                    full_size += 1;
                    for y in [top - 300, top - 1, top, top + 1, top + 300] {
                        let is_solid = world.voxel_at(at(y)) == Voxel::Solid;
                        assert_eq!(self.cell(at(y)), Some((0, is_solid)), "{:?}", at(y));
                    }
                } else {
                    // Slopes within a voxel, and those that it leaves out.
                    let apart = 3 << level;
                    assert_eq!(self.cell(at(top - apart)), Some((level, true)));
                    assert_eq!(self.cell(at(top + apart)), Some((level, false)));
                }
            }
            full_size
        }
    }

    #[test]
    fn a_flight_never_shows_a_hole_or_a_wrong_voxel() {
        let mut fixture = Fixture::new(small(), 16);
        let mut direction = unit(START);
        fixture.settle(&fixture.above(direction, 2.0));
        let mut versions = BTreeSet::new();
        for step in 0..240 {
            // Down to the ground and up to where the planet is a ball, ever faster.
            let height = 2.0 * 1.06f64.powi(120 - (step - 120i32).abs());
            let camera = fixture.above(direction, height);
            direction = unit(sum([
                (1.0, direction),
                (0.1 * height / RADIUS, camera.ahead),
            ]));
            fixture.frame(&camera);
            versions.insert(fixture.streamer.cut().version());
            if step % 8 == 0 {
                fixture.assert_right(&camera);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(versions.len() > 100, "{}", versions.len());
        let camera = fixture.above(direction, 2.0);
        fixture.settle(&camera);
        assert!(fixture.assert_right(&camera) > 100);
    }

    #[test]
    fn detail_keeps_up_with_a_camera_that_never_stops() {
        // Without threads, so that it does not matter what else the computer is doing.
        let mut fixture = Fixture::with_workers(small(), 16, 0);
        let height = 100.0;
        let mut direction = unit(START);
        let start = fixture.above(direction, height);
        fixture.frame(&start);
        while fixture.streamer.is_loading() {
            fixture.build(1000);
            fixture.frame(&start);
        }
        fixture.speed = height;
        let distance = length(start.position);
        for step in 0..180 {
            // As far each second as it is high above the ground, for 60 images per second.
            let camera = Camera::new(direction, distance, 0.0);
            direction = unit(sum([
                (1.0, direction),
                (height / 60.0 / RADIUS, camera.ahead),
            ]));
            fixture.frame(&camera);
            // What a single thread builds until the next one.
            fixture.build(10);
            let demand = Demand {
                view: fixture.view(&camera),
                now: Instant::now(),
                quality: 1.0,
                is_patient: true,
            };
            let need = (fixture.streamer.cut()).greatest_need(demand, fixture.streamer.range());
            assert!(need < 1.1, "{step}: {need}");
        }
    }

    #[test]
    fn a_level_that_the_camera_only_passes_waits_until_it_is_slower() {
        let mut fixture = Fixture::with_workers(small(), 16, 0);
        let camera = fixture.above(START, 2.0);
        let shows = |fixture: &Fixture, level: u32| {
            (fixture.streamer.cut().shown()).any(|(column, _)| column.level == level)
        };
        // Full-size sectors are 16 metres wide.
        fixture.speed = 1000.0;
        for speed in [1000.0, 0.0] {
            fixture.speed = speed;
            fixture.frame(&camera);
            while fixture.streamer.is_loading() {
                fixture.build(100);
                fixture.frame(&camera);
            }
            assert_eq!(shows(&fixture, 0), speed == 0.0);
            assert!(shows(&fixture, 1));
        }
    }

    #[test]
    fn edits_appear_and_free_the_columns_that_they_replace() {
        let mut fixture = Fixture::new(small(), 16);
        let camera = fixture.above(START, 2.0);
        fixture.settle(&camera);
        let globe = fixture.streamer.terrain().globe();
        let (face, [x, z]) = globe.column(unit(START));
        let top = fixture.streamer.terrain().height(face, [x, z]) as i64;
        let tower = |y| VoxelCoordinate {
            face,
            x: x + 40,
            y,
            z,
        };
        // It ends far above all that was in sight before.
        for y in (top..top + 60).chain([top + 5000]) {
            for i in 0..16 {
                let p = tower(y);
                let voxel = VoxelCoordinate {
                    x: p.x + i % 4,
                    z: p.z + i / 4,
                    ..p
                };
                fixture.streamer.set_voxel(voxel, Voxel::Solid);
            }
        }
        fixture.wait(&camera, |fixture| {
            fixture.cell(tower(top + 59)) == Some((0, true))
                && fixture.cell(tower(top + 5000)) == Some((0, true))
        });
        assert_eq!(fixture.cell(tower(top + 60)), Some((0, false)));
        fixture.settle(&camera);
        fixture.frame(&camera);
        assert!(fixture.streamer.retired.is_empty());
        let levels: BTreeSet<_> = fixture.replaced.iter().map(|(level, _)| *level).collect();
        assert!(levels.len() > 3, "{levels:?}");
    }

    #[test]
    fn a_teleport_loads_the_new_place() {
        let mut fixture = Fixture::new(small(), 16);
        fixture.settle(&fixture.above(START, 2.0));
        let far = fixture.above([-1.0, -0.3, 0.4], 2.0);
        fixture.settle(&far);
        assert!(fixture.assert_right(&far) > 100);
    }

    #[test]
    fn no_ground_stays_once_the_planet_is_too_far_away_for_its_voxels() {
        let terrain = Terrain::new(DEFAULT_SEED, 300.0);
        let mut fixture = Fixture::new(World::new(terrain), 16);
        for (height, are_voxels_visible) in [(20.0, true), (1e6, false), (300.0, true)] {
            let camera = Camera::new(unit(START), 300.0 + height, 0.0);
            fixture.settle(&camera);
            // What nobody needs may be needed again soon.
            fixture.streamer.view = None;
            std::thread::sleep(Duration::from_millis(1100));
            fixture.settle(&camera);
            let streamer = &fixture.streamer;
            assert_eq!(streamer.is_covered(), are_voxels_visible);
            assert_eq!(streamer.cut().shown().count() > 0, are_voxels_visible);
            assert_eq!(streamer.cut().others().count() > 0, are_voxels_visible);
        }
    }

    #[test]
    fn the_way_around_a_corner_shows_every_face_in_its_place() {
        let mut world = World::new(Terrain::new(DEFAULT_SEED, 2000.0));
        // Blocks above the ground of all three faces around the corner where the axes are alike: the
        // lowest voxel of each.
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
        for step in 0..8 {
            let turn = f64::from(step) * std::f64::consts::PI / 4.0;
            let direction = unit([0, 1, 2].map(|axis| {
                let third = f64::from(axis) * std::f64::consts::PI / 1.5;
                1.0 + 0.04 * (turn + third).cos()
            }));
            let camera = Camera::new(direction, 2062.0, 0.0);
            fixture.settle(&camera);
            fixture.assert_right(&camera);
            for block in &blocks {
                let (level, is_solid) = fixture.cell(*block).unwrap();
                let above = VoxelCoordinate {
                    y: block.y + edge,
                    ..*block
                };
                assert!(is_solid && level < 3, "{level}");
                assert_eq!(fixture.cell(above), Some((level, false)));
            }
        }
    }

    #[test]
    fn ground_that_never_fitted_in_memory_stays_away() {
        let mut fixture = Fixture::new(small(), 0);
        let camera = fixture.above(START, 2.0);
        fixture.settle(&camera);
        assert_eq!(fixture.streamer.cut().shown().count(), 0);
        assert!(!fixture.streamer.is_covered());
        assert!(fixture.streamer.memory.retry.is_some());
    }

    #[test]
    fn full_memory_costs_detail_instead_of_ground() {
        let mut fixture = Fixture::new(small(), 1);
        let mut direction = unit(START);
        let mut camera = fixture.above(direction, 2.0);
        fixture.streamer.memory.delay = LONGEST_MEMORY_RETRY;
        // Only some of the largest places are left.
        let mut hoard = exhaust(&fixture.streamer.storage);
        for allocation in hoard.drain(..48) {
            fixture.streamer.storage.free(allocation);
        }
        for step in 0..12 {
            fixture.settle(&camera);
            assert!(fixture.streamer.is_covered(), "{step}");
            fixture.assert_right(&camera);
            camera = fixture.above(direction, 2.0);
            direction = unit(sum([(1.0, direction), (40.0 / RADIUS, camera.ahead)]));
        }
        assert!(fixture.streamer.memory.retry.is_some());
        assert!((CLOSEST..1.0).contains(&fixture.streamer.memory.share));
    }

    #[test]
    fn edits_without_memory_take_it_from_what_is_far_away() {
        let mut fixture = Fixture::new(small(), 16);
        let camera = fixture.above(START, 2.0);
        fixture.rest(&camera);
        let mut hoard = exhaust(&fixture.streamer.storage);
        // Long enough for nothing to be tried again before the test says so.
        fixture.streamer.memory.delay = LONGEST_MEMORY_RETRY;
        let globe = fixture.streamer.terrain().globe();
        let (face, [x, z]) = globe.column(unit(START));
        let y = fixture.streamer.terrain().height(face, [x, z]) as i64 + 40;
        let edit = VoxelCoordinate { face, x, y, z };
        assert!(fixture.streamer.set_voxel(edit, Voxel::Solid));
        fixture.settle(&camera);
        assert_eq!(fixture.cell(edit), Some((0, true)));
        assert!(fixture.streamer.memory.share < 1.0);
        fixture.assert_right(&camera);

        // Without any that could have less detail, it has to wait.
        fixture.streamer.memory.share = CLOSEST;
        fixture.streamer.view = None;
        fixture.rest(&camera);
        hoard.extend(exhaust(&fixture.streamer.storage));
        for i in 0..400 {
            let p = VoxelCoordinate {
                x: x + i % 20,
                y: y + 2,
                z: z + i / 20,
                ..edit
            };
            assert!(fixture.streamer.set_voxel(p, Voxel::Solid));
        }
        fixture.settle(&camera);
        let last = VoxelCoordinate { y: y + 2, ..edit };
        assert!(fixture.streamer.memory.is_full);
        assert!(fixture.streamer.next_update().unwrap() > LOADING_CHECK);
        for allocation in hoard {
            fixture.streamer.storage.free(allocation);
        }
        fixture.streamer.memory.retry = Some(Instant::now());
        fixture.settle(&camera);
        fixture.frame(&camera);
        assert_eq!(fixture.cell(last), Some((0, true)));
        assert_eq!(fixture.streamer.next_update(), None);
        assert_eq!(fixture.streamer.memory.delay, MEMORY_RETRY);
        assert_eq!(fixture.streamer.memory.share, 1.0);
        fixture.assert_right(&camera);
    }

    #[test]
    fn detail_gets_less_step_by_step_and_the_wait_for_memory_doubles() {
        let mut memory = Fixture::with_workers(small(), 0, 0).streamer.memory;
        let frames = FrameProgress {
            submitted: 5,
            completed: 3,
        };
        memory.run_out(frames);
        assert_eq!((memory.share, memory.delay), (CLOSER, 2 * MEMORY_RETRY));
        assert!(memory.is_waiting && memory.freed_after == 5 && !memory.may_ask());
        while memory.share > CLOSEST {
            assert!(!memory.is_full);
            memory.run_out(frames);
        }
        assert!(!memory.is_full);
        memory.run_out(frames);
        assert!(memory.is_full);
        assert_eq!(memory.delay, 2 * MEMORY_RETRY);
        memory.retry = None;
        memory.run_out(frames);
        assert_eq!(memory.delay, 4 * MEMORY_RETRY);
    }

    #[test]
    fn the_ground_follows_the_camera_while_voxels_change_every_frame() {
        let mut fixture = Fixture::new(small(), 16);
        fixture.settle(&fixture.above(START, 2.0));
        let globe = fixture.streamer.terrain().globe();
        let (face, [x, z]) = globe.column(unit(START));
        let y = fixture.streamer.terrain().height(face, [x, z]) as i64 + 20;
        let camera = fixture.above([0.3, 1.0, -0.1], 2.0);
        let start = Instant::now();
        for i in 0.. {
            let value = [Voxel::Solid, Voxel::Air][i % 2];
            assert!((fixture.streamer).set_voxel(VoxelCoordinate { face, x, y, z }, value));
            fixture.frame(&camera);
            let own = globe.column(unit(camera.position));
            let own = fixture.streamer.cut().shown_at(own.0, own.1);
            if own.is_some_and(|(column, _)| column.level == 0) {
                break;
            }
            assert!(start.elapsed() < PATIENCE, "never moved");
            std::thread::sleep(Duration::from_millis(5));
        }
        fixture.settle(&camera);
        fixture.assert_right(&camera);
    }
}
