//! Which columns of ground there are, and which of them are shown.
//!
//! Each of the cube's faces is a tree of squares. A square is a column of sectors, and has four
//! with voxels half as wide below it. One is divided where its voxels would look too large, and
//! stays loaded for as long as its parts are wanted. It is shown until all four of them are there, so
//! nothing ever lacks. Above the coarsest squares with voxels there are ever larger ones without,
//! which only lead to them.

use crate::{
    column::Extent,
    globe::{Face, Globe},
    pose::Grid,
    sector::SectorColumn,
    storage::Allocation,
    terrain::FLAT_LEVEL,
    vector::{Vector, dot, length, sum},
    view::{Sight, View},
    world::{CHUNK_EDGE, ChunkPosition, SECTOR_EDGE, VOXEL_EDGE, VoxelCoordinate, World},
};
use std::{
    collections::HashMap,
    f64::consts::PI,
    time::{Duration, Instant},
};

/// Levels of voxels, from full-size ones to the coarsest ones that any ground has.
pub const LEVELS: usize = FLAT_LEVEL as usize;
/// The largest edge of voxels on the screen, in pixels, for squares that are not divided any
/// further: wherever the camera may turn, by their distance, and of those in view also by how deep
/// they lie. That counts more far from the image's middle, but single voxels cannot be told
/// apart before `distinct_width` in `shaders/shading.glsl`.
const LARGEST_VOXEL: f64 = 0.45;
const LARGEST_VOXEL_IN_VIEW: f64 = 0.8;
/// Squares closer than so many of their own cells are divided in any case, because the light from
/// all around needs voxels of every size around the camera.
pub const LEAST_REACH: f64 = 5.5 * SECTOR_EDGE as f64;
/// Others are not divided from so many cells on wherever the camera may turn, however many pixels an
/// image has.
pub const GREATEST_REACH: f64 = 15.0 * SECTOR_EDGE as f64;
/// Squares remain divided until their voxels are so much smaller than they have to be, and for a
/// while after that in case the camera turns back.
const KEPT: f64 = 0.8;
pub const PATIENCE: Duration = Duration::from_secs(1);
/// Sectors of a level that a camera may pass each second for the level to be worth loading. A
/// faster one leaves them behind in less than half a second, and takes more work than all others.
const FASTEST: f64 = 32.0;
/// How much further than the horizon ground is loaded, so that it is there when the camera rises.
const SPARE_SIGHT: f64 = 1.1;
/// Cells that the ground may reach beyond that of a square whose voxels are twice as wide.
const SURPRISE: f64 = 16.0;
/// How much more what is in view matters than the rest.
const IN_VIEW: f64 = 4.0;

const NONE: u32 = u32::MAX;

/// Where a square's ground is.
struct Shape {
    /// The middle of a ball around it, and how large that is, in metres.
    middle: Vector,
    radius: f64,
    /// The box that it fills, unless the grid is too bent for that: from metres to cells, and half
    /// its size with room for the bend.
    cells: Option<([Vector; 3], Vector)>,
    /// Metres across a cell.
    cell: f64,
}
/// More cells than that, and a box says little about where bent ground is.
const LARGEST_BEND: f64 = 8.0;
impl Shape {
    /// Of a square with ground between two rows of cells. O(1).
    fn new(globe: Globe, column: SectorColumn, rows: [f64; 2]) -> Self {
        let grid = Grid {
            globe,
            tile: column.face.tile(),
            level: column.level,
        };
        let cell = f64::from(1u32 << column.level) * VOXEL_EDGE;
        let edge = globe.edge as f64 / f64::from(1u32 << column.level);
        let sector = SECTOR_EDGE as f64;
        let first = [column.x, column.z].map(|axis| axis as f64 * sector);
        let half = first.map(|axis| 0.5 * ((axis + sector).min(edge) - axis));
        let middle = [
            first[0] + half[0],
            0.5 * (rows[0] + rows[1]),
            first[1] + half[1],
        ];
        let half = [half[0], 0.5 * (rows[1] - rows[0]).max(1.0), half[1]];
        // The largest squares are as good as whole faces, which no box describes.
        if edge > sector {
            let fit = grid.fit(middle, half);
            let bend = fit.bend(half);
            if bend.into_iter().fold(0.0, f64::max) < LARGEST_BEND {
                let sides = [0, 1, 2].map(|i| (half[i] + bend[i]) / length(fit.cells[i]));
                return Self {
                    middle: fit.middle,
                    // In the caps around corners, x and z are not at right angles.
                    radius: 1.2 * length(sides),
                    cells: Some((fit.cells, [0, 1, 2].map(|i| half[i] + bend[i]))),
                    cell,
                };
            }
        }
        let centre = grid.point(middle);
        let radius = (0..8)
            .map(|corner| {
                let side = |axis: usize| f64::from(corner >> axis & 1) * 2.0 - 1.0;
                let corner = [0, 1, 2].map(|axis| middle[axis] + side(axis) * half[axis]);
                length(sum([(1.0, grid.point(corner)), (-1.0, centre)]))
            })
            .fold(0.0, f64::max);
        Self {
            middle: centre,
            radius,
            cells: None,
            cell,
        }
    }
    /// How far away its ground is at least, in cells. O(1).
    fn away(&self, way: Vector) -> f64 {
        match &self.cells {
            Some((cells, half)) => {
                let beyond =
                    [0, 1, 2].map(|axis| (dot(cells[axis], way).abs() - half[axis]).max(0.0));
                length(beyond)
            }
            None => (length(way) - self.radius).max(0.0) / self.cell,
        }
    }
}

/// A column in graphics memory.
pub struct Stored {
    /// Which version of the world it shows.
    pub version: u32,
    pub allocation: Allocation,
    pub extent: Extent,
}

struct Node {
    column: SectorColumn,
    shape: Shape,
    /// Between which rows of cells its ground is, as far as that is known.
    rows: [f64; 2],
    /// Those with voxels half as wide, or [`NONE`] for those that would lie beside the face.
    children: Option<[u32; 4]>,
    /// The version of the world that it should show, and what it has.
    version: u32,
    stored: Option<Stored>,
    is_shown: bool,
    /// Heights in sectors where that has edits which what is stored lacks.
    outdated: Vec<i64>,
    /// When it no longer has to stay divided.
    kept: Instant,
}

impl Node {
    /// Lets its ground reach to some rows as well. O(1).
    fn spread(&mut self, globe: Globe, rows: [f64; 2]) {
        let rows = joined(self.rows, rows);
        if rows != self.rows {
            self.rows = rows;
            self.shape = Shape::new(globe, self.column, rows);
        }
    }
}
/// The range that holds two others.
fn joined(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0].min(b[0]), a[1].max(b[1])]
}

/// What a choice depends on.
#[derive(Clone, Copy)]
pub struct Demand {
    pub view: View,
    pub now: Instant,
    /// The share of how far each level should reach that there is memory for.
    pub quality: f64,
    /// Whether what may soon be needed again is kept.
    pub is_patient: bool,
}
/// How far away squares are divided, in their cells, and what is in sight.
struct Scope {
    demand: Demand,
    around: f64,
    in_view: f64,
    deep: f64,
    /// The angle to the horizon, as seen from the planet's centre, and its cosine.
    horizon: f64,
    cosine: f64,
    up: Vector,
}

/// A column that has to be built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wanted {
    pub column: SectorColumn,
    pub version: u32,
    /// Those with a higher one come first.
    pub priority: f64,
}

/// What has been chosen.
#[derive(Default)]
pub struct Choice {
    /// The nodes that are shown, and all others that are loaded.
    shown: Vec<u32>,
    others: Vec<u32>,
    pub wanted: Vec<Wanted>,
    /// Whether voxels show all ground that can be seen.
    pub is_covered: bool,
}

pub struct Cut {
    globe: Globe,
    /// Of squares with voxels.
    levels: u32,
    nodes: Vec<Node>,
    /// Places in it that are free.
    free: Vec<u32>,
    faces: [u32; 6],
    found: HashMap<SectorColumn, u32>,
    /// Between which rows of cells there are edits, for every square with some.
    edited: HashMap<SectorColumn, [f64; 2]>,
    choice: Choice,
    /// What was shown before.
    before: Vec<u32>,
    /// What is no longer needed.
    dropped: Vec<Allocation>,
    /// Counts changes of what is loaded or shown.
    version: u64,
    /// A bit for each level that has loaded or dropped something since the last time.
    changed: u32,
    /// How far away squares may be, in metres, and still be divided into full-size voxels.
    reach: f64,
}
impl Cut {
    /// Nothing of a world. O(edited chunks).
    pub fn new(world: &World) -> Self {
        let terrain = world.terrain();
        let globe = terrain.globe();
        // The first level on which a face is a single square.
        let sectors = globe.edge as f64 / SECTOR_EDGE as f64;
        let top = (sectors.log2().ceil().max(0.0) as u32).max(terrain.levels());
        let mut cut = Self {
            globe,
            levels: terrain.levels(),
            nodes: Vec::new(),
            free: Vec::new(),
            faces: [NONE; 6],
            found: HashMap::new(),
            edited: HashMap::new(),
            choice: Choice::default(),
            before: Vec::new(),
            dropped: Vec::new(),
            version: 0,
            changed: 0,
            reach: 0.0,
        };
        let rows = terrain
            .range()
            .map(|height| height / f64::from(1u32 << top));
        cut.faces = Face::ALL.map(|face| {
            let column = SectorColumn {
                face,
                level: top,
                x: 0,
                z: 0,
            };
            cut.add(column, rows)
        });
        for (chunk, _) in world.all_edited_chunks() {
            cut.widen(chunk);
        }
        cut
    }

    /// The square of a level that a voxel lies in.
    pub fn column(p: VoxelCoordinate, level: u32) -> SectorColumn {
        let [x, z] = [p.x, p.z].map(|axis| (axis >> level).div_euclid(SECTOR_EDGE as i64));
        SectorColumn {
            face: p.face,
            level,
            x,
            z,
        }
    }
    /// Notes that a chunk has edits, so that it is as close to the camera as its place is, however
    /// far away the ground may be. O(levels).
    pub fn widen(&mut self, chunk: ChunkPosition) {
        let top = self.nodes[self.faces[0] as usize].column.level;
        let p = chunk.lowest_voxel();
        let ends = [p.y, p.y + CHUNK_EDGE as i64].map(|row| row as f64);
        for level in 0..=top {
            let column = Self::column(p, level);
            // Not whole cells, as squares without voxels pass their rows on to those below, where
            // that would be a long way.
            let these = ends.map(|row| row / f64::from(1u32 << level));
            let rows = self.edited.entry(column).or_insert(these);
            *rows = joined(*rows, these);
            if let Some(index) = self.found.get(&column) {
                self.nodes[*index as usize].spread(self.globe, *rows);
            }
        }
    }

    fn add(&mut self, column: SectorColumn, rows: [f64; 2]) -> u32 {
        let rows = (self.edited.get(&column)).map_or(rows, |edited| joined(rows, *edited));
        let node = Node {
            shape: Shape::new(self.globe, column, rows),
            column,
            rows,
            children: None,
            version: 0,
            stored: None,
            is_shown: false,
            outdated: Vec::new(),
            kept: Instant::now(),
        };
        let index = match self.free.pop() {
            Some(index) => {
                self.nodes[index as usize] = node;
                index
            }
            None => {
                self.nodes.push(node);
                self.nodes.len() as u32 - 1
            }
        };
        self.found.insert(column, index);
        index
    }
    /// Adds the four squares below one. O(1).
    fn divide(&mut self, index: u32) -> [u32; 4] {
        let node = &self.nodes[index as usize];
        let SectorColumn { face, level, x, z } = node.column;
        let rows = match &node.stored {
            Some(stored) => {
                let [lowest, highest] = stored.extent.surface.map(f64::from);
                [2.0 * lowest - SURPRISE, 2.0 * highest + SURPRISE]
            }
            // These have room for everything already.
            None => node.rows.map(|row| 2.0 * row),
        };
        let edge = self.globe.edge as f64 / f64::from(1u32 << (level - 1));
        let children = [0, 1, 2, 3].map(|child| {
            let column = SectorColumn {
                face,
                level: level - 1,
                x: 2 * x + child % 2,
                z: 2 * z + child / 2,
            };
            let is_beside = |axis: i64| axis as f64 * SECTOR_EDGE as f64 >= edge;
            if is_beside(column.x) || is_beside(column.z) {
                NONE
            } else {
                self.add(column, rows)
            }
        });
        self.nodes[index as usize].children = Some(children);
        children
    }
    /// Drops all squares below one. O(those).
    fn join(&mut self, index: u32) {
        let Some(children) = self.nodes[index as usize].children.take() else {
            return;
        };
        for child in children.into_iter().filter(|child| *child != NONE) {
            self.join(child);
            let node = &mut self.nodes[child as usize];
            self.found.remove(&node.column);
            if let Some(stored) = node.stored.take() {
                self.dropped.push(stored.allocation);
                self.version += 1;
                self.changed |= 1 << node.column.level;
            }
            self.free.push(child);
        }
    }

    /// What is no longer needed since the last time, which frames in flight may still read.
    pub fn dropped(&mut self) -> impl Iterator<Item = Allocation> + '_ {
        self.dropped.drain(..)
    }
    /// Drops everything. O(squares).
    #[cfg(test)]
    pub fn clear(&mut self) {
        for face in self.faces {
            self.join(face);
        }
    }

    /// Takes in a column that has been built. It changes nothing before the next choice. Returns the
    /// heights in sectors of edits that show now, or gives back what nobody wants any more. O(1).
    pub fn store(&mut self, column: SectorColumn, stored: Stored) -> Vec<i64> {
        let Some(node) = (self.found.get(&column)).map(|index| &mut self.nodes[*index as usize])
        else {
            self.dropped.push(stored.allocation);
            return Vec::new();
        };
        // From now on, it is known where its ground is.
        let surface = stored.extent.surface.map(f64::from);
        let rows = (self.edited.get(&column)).map_or(surface, |edited| joined(surface, *edited));
        if rows != node.rows {
            node.rows = rows;
            node.shape = Shape::new(self.globe, column, rows);
        }
        let outdated = if stored.version == node.version {
            std::mem::take(&mut node.outdated)
        } else {
            node.outdated.clone()
        };
        let before = node.stored.replace(stored);
        self.dropped.extend(before.map(|stored| stored.allocation));
        self.version += 1;
        self.changed |= 1 << column.level;
        outdated
    }
    /// Notes that a column has changed at a height in sectors. O(1).
    pub fn outdate(&mut self, column: SectorColumn, y: i64) {
        if let Some(index) = self.found.get(&column) {
            let node = &mut self.nodes[*index as usize];
            node.version += 1;
            if !node.outdated.contains(&y) {
                node.outdated.push(y);
            }
        }
    }
    pub fn is_loaded(&self, column: SectorColumn) -> bool {
        (self.found.get(&column)).is_some_and(|index| self.nodes[*index as usize].stored.is_some())
    }

    /// Counts changes of what is loaded or shown.
    pub fn version(&self) -> u64 {
        self.version
    }
    /// A bit for each level that has loaded or dropped something since the last call.
    pub fn changed(&mut self) -> u32 {
        std::mem::take(&mut self.changed)
    }

    /// The columns that are shown: none lies above another, and no ground lacks that is loaded.
    pub fn shown(&self) -> impl Iterator<Item = (SectorColumn, &Stored)> {
        self.these(&self.choice.shown)
    }
    /// All others that are loaded.
    pub fn others(&self) -> impl Iterator<Item = (SectorColumn, &Stored)> {
        self.these(&self.choice.others)
    }
    fn these<'a>(
        &'a self,
        nodes: &'a [u32],
    ) -> impl Iterator<Item = (SectorColumn, &'a Stored)> + 'a {
        nodes.iter().filter_map(|index| {
            let node = &self.nodes[*index as usize];
            Some((node.column, node.stored.as_ref()?))
        })
    }
    /// The one that shows a column of full-size voxels, if any does. O(levels).
    pub fn shown_at(&self, face: Face, [x, z]: [i64; 2]) -> Option<(SectorColumn, &Stored)> {
        let place = VoxelCoordinate { face, x, y: 0, z };
        (0..self.levels).find_map(|level| {
            let column = Self::column(place, level);
            let node = &self.nodes[*self.found.get(&column)? as usize];
            let stored = node.stored.as_ref().filter(|_| node.is_shown)?;
            Some((column, stored))
        })
    }
    /// How many times larger than they may the voxels of any column look that is shown.
    #[cfg(test)]
    pub fn greatest_need(&self, demand: Demand, range: [f64; 2]) -> f64 {
        let scope = Scope::new(self.globe, demand, range);
        let nodes = self
            .choice
            .shown
            .iter()
            .map(|index| &self.nodes[*index as usize]);
        (nodes.filter(|node| node.column.level > 0))
            .map(|node| scope.look(&node.shape, true).need)
            .fold(0.0, f64::max)
    }
    pub fn choice(&self) -> &Choice {
        &self.choice
    }
    /// How far away ground may be, in metres, before voxels twice as wide as full-size ones show it.
    /// Those wait twice as long, and so on.
    pub fn reach(&self) -> f64 {
        self.reach
    }

    /// Chooses anew what is wanted and what is shown. O(squares that are wanted or loaded).
    pub fn choose(&mut self, demand: Demand, range: [f64; 2]) {
        let scope = Scope::new(self.globe, demand, range);
        std::mem::swap(&mut self.choice.shown, &mut self.before);
        self.choice.shown.clear();
        self.choice.others.clear();
        self.choice.wanted.clear();
        self.choice.is_covered = true;
        self.reach = scope.around.max(scope.in_view) * VOXEL_EDGE;
        for face in self.faces {
            self.visit(face, &scope, f64::INFINITY);
        }
        if self.choice.shown != self.before {
            self.version += 1;
            for index in &self.before {
                self.nodes[*index as usize].is_shown = false;
            }
            for index in &self.choice.shown {
                self.nodes[*index as usize].is_shown = true;
            }
        }
    }

    /// Goes through a square and all below it. Returns whether all of its ground is loaded that has to be.
    fn visit(&mut self, index: u32, scope: &Scope, priority: f64) -> bool {
        let node = &self.nodes[index as usize];
        let level = node.column.level;
        let has_voxels = level < self.levels;
        let look = scope.look(&node.shape, has_voxels);
        let is_stored = node.stored.is_some();
        if has_voxels
            && node
                .stored
                .as_ref()
                .is_none_or(|stored| stored.version != node.version)
        {
            self.choice.wanted.push(Wanted {
                column: node.column,
                version: node.version,
                priority,
            });
        }

        let now = scope.demand.now;
        let may_divide = level > 0 && look.need > 0.0;
        let sector = SECTOR_EDGE as f64 * f64::from(1u32 << level.saturating_sub(1));
        let is_worth = node.children.is_some() || scope.demand.view.speed <= FASTEST * sector;
        let is_wanted = may_divide && look.need > 1.0 && is_worth;
        // Without memory to spare, there is none for what is not needed.
        let kept = if scope.demand.is_patient { KEPT } else { 1.0 };
        let is_kept = node.children.is_some()
            && level > 0
            && (look.need > kept || scope.demand.is_patient && now < node.kept);
        let mut is_divided = false;
        if is_wanted || is_kept {
            if is_wanted {
                self.nodes[index as usize].kept = now + PATIENCE;
            }
            let children = match self.nodes[index as usize].children {
                Some(children) => children,
                None => self.divide(index),
            };
            let first = self.choice.shown.len();
            // Voxels look as wrong as those that are shown in their place. Coarser ones come first
            // where not even these are there.
            let mut urgency = look.need * if look.is_in_view { IN_VIEW } else { 1.0 };
            if !has_voxels {
                urgency = f64::MAX;
            } else if !is_stored {
                urgency = urgency.max(0.5 * priority);
            }
            let urgency = urgency.min(0.5 * priority);
            is_divided = true;
            for child in children.into_iter().filter(|child| *child != NONE) {
                is_divided &= self.visit(child, scope, urgency);
            }
            if has_voxels && is_stored && !(is_divided && look.need > kept) {
                let Choice { shown, others, .. } = &mut self.choice;
                others.extend(shown.drain(first..));
                is_divided = false;
            }
        } else {
            self.join(index);
        }
        if is_stored {
            let choice = &mut self.choice;
            let list = if is_divided {
                &mut choice.others
            } else {
                &mut choice.shown
            };
            list.push(index);
        } else if !is_divided && look.is_visible {
            self.choice.is_covered = false;
        }
        // Behind the horizon, nothing lacks where not even voxels are wanted.
        is_stored || is_divided || !has_voxels && !look.is_visible
    }
}

/// How a square looks.
struct Look {
    /// How many times larger its voxels look than they may. Zero behind the horizon.
    need: f64,
    is_in_view: bool,
    is_visible: bool,
}
impl Scope {
    fn new(globe: Globe, demand: Demand, range: [f64; 2]) -> Self {
        let View { place, .. } = demand.view;
        let distance = length(place);
        let horizon = SPARE_SIGHT * Sight::from(globe, range, distance).angle;
        let reach = |pixel: f64, largest: f64| demand.quality / (largest * pixel);
        Self {
            demand,
            around: reach(demand.view.pixel_around(), LARGEST_VOXEL)
                .clamp(demand.quality * LEAST_REACH, GREATEST_REACH),
            in_view: reach(demand.view.pixel(), LARGEST_VOXEL),
            deep: reach(demand.view.pixel(), LARGEST_VOXEL_IN_VIEW),
            horizon,
            cosine: horizon.min(PI).cos(),
            up: place.map(|axis| axis / distance),
        }
    }
    /// O(1).
    fn look(&self, shape: &Shape, has_voxels: bool) -> Look {
        let view = &self.demand.view;
        let from_centre = length(shape.middle);
        let cosine = dot(shape.middle, self.up) / from_centre;
        let reach = || (shape.radius / from_centre).min(1.0).asin();
        if cosine < self.cosine && cosine.max(-1.0).acos() - reach() > self.horizon {
            return Look {
                need: 0.0,
                is_in_view: false,
                is_visible: false,
            };
        }
        let way = sum([(1.0, shape.middle), (-1.0, view.place)]);
        let away = shape.away(way).max(1e-3);
        let mut need = self.around / away;
        let depth = view.depth(way, shape.radius);
        // Squares without voxels only have to be divided where others show some all around.
        if let Some(depth) = depth.filter(|_| has_voxels) {
            // Nothing in the image lies less deep than in its corners.
            let depth = (depth / shape.cell).max(view.least_depth() * away);
            need = need.max(self.in_view / away).max(self.deep / depth);
        }
        Look {
            need,
            is_in_view: depth.is_some(),
            is_visible: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        camera::Camera,
        random::Random,
        terrain::{DEFAULT_SEED, Terrain},
        vector::unit,
        world::EARTH_RADIUS,
        world::{Voxel, VoxelCoordinate},
    };

    /// Whatever the image's shape, and wherever in it a square is.
    #[test]
    fn an_edit_brings_no_other_ground_closer() {
        let terrain = Terrain::new(DEFAULT_SEED, EARTH_RADIUS);
        let globe = terrain.globe();
        let up = unit([0.1, 1.0, 0.3]);
        let camera = Camera::new(up, terrain.ground(up) + 2.0, 0.0);
        let squares = |is_edited: bool| {
            let mut world = World::new(terrain);
            if is_edited {
                let below = globe.height(length(camera.position)).floor() as i64 - 200;
                let (face, [x, z]) = globe.column(up);
                let p = VoxelCoordinate {
                    face,
                    x,
                    y: below,
                    z,
                };
                assert!(world.set_voxel(p, Voxel::Air));
            }
            let mut cut = Cut::new(&world);
            let demand = Demand {
                view: View::new(&camera, [1920, 1080]),
                now: Instant::now(),
                quality: 1.0,
                is_patient: true,
            };
            cut.choose(demand, world.range());
            cut.found.len()
        };
        let [before, after] = [false, true].map(squares);
        assert!(before > 5000, "{before}");
        assert!(after < before + before / 20, "{before} {after}");
    }

    #[test]
    fn a_square_is_divided_before_any_of_its_voxels_looks_too_large() {
        let globe = Terrain::new(DEFAULT_SEED, EARTH_RADIUS).globe();
        let mut random = Random::new(&[5]);
        let mut uniform = |low: f64, high: f64| low + (high - low) * random.share();
        let (mut widest, mut seen) = (0.0f64, 0);
        for [width, height] in [[2560, 1440], [5120, 1440], [1000, 3000]] {
            for _ in 0..4000 {
                let up = unit([uniform(-0.6, 0.6), 1.0, uniform(-0.6, 0.6)]);
                let above = 2f64.powf(uniform(0.0, 17.0));
                let camera = Camera::new(up, EARTH_RADIUS + above, uniform(-1.5, 0.5));
                let view = View::new(&camera, [width, height]);
                let demand = Demand {
                    view,
                    now: Instant::now(),
                    quality: 1.0,
                    is_patient: true,
                };
                let scope = Scope::new(globe, demand, [-100.0, 100.0]);
                // A square of any level about as far away as it begins to matter.
                let level = 1 + uniform(0.0, 12.99) as u32;
                let grid = |face: Face| Grid {
                    globe,
                    tile: face.tile(),
                    level,
                };
                let cell = f64::from(1u32 << level) * VOXEL_EDGE;
                let away = cell / view.pixel() * uniform(0.0, 5.0);
                let (sine, cosine) = uniform(-1.2, 1.2).sin_cos();
                let way = [(cosine, camera.ahead), (sine, camera.right())];
                let place = sum([(1.0, camera.position), (away, sum(way))]);
                let (face, column) = globe.column(unit(place));
                let [x, z] = column.map(|axis| (axis >> level).div_euclid(SECTOR_EDGE as i64));
                let row = globe.height(length(place)) / f64::from(1u32 << level);
                let rows = [row - uniform(0.0, 50.0), row + uniform(0.0, 50.0)];
                let shape = Shape::new(globe, SectorColumn { face, level, x, z }, rows);
                let look = scope.look(&shape, true);
                if !look.is_visible || look.need > 1.0 {
                    continue;
                }
                let half_height = f64::from(camera.half_height());
                let half_width = half_height * f64::from(width) / f64::from(height);
                let mut is_seen = false;
                for i in 0..9 * 9 * 2u32 {
                    let cells = [i % 9, i / 9 % 9].map(|axis| 32.0 * f64::from(axis));
                    let edge = SECTOR_EDGE as f64;
                    let point = [
                        x as f64 * edge + cells[0],
                        rows[i as usize / 81],
                        z as f64 * edge + cells[1],
                    ];
                    let way = sum([(1.0, grid(face).point(point)), (-1.0, camera.position)]);
                    let depth = dot(way, camera.ahead);
                    let is_inside = dot(way, camera.right()).abs() <= half_width * depth
                        && dot(way, camera.above).abs() <= half_height * depth;
                    if is_inside {
                        is_seen = true;
                        widest = widest.max(cell / (depth * view.pixel()));
                    }
                }
                seen += u32::from(is_seen);
            }
        }
        assert!(seen > 1000, "{seen}");
        assert!(
            (0.7..1.02 * LARGEST_VOXEL_IN_VIEW).contains(&widest),
            "{widest}"
        );
    }
}
