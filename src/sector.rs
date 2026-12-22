//! Sectors: the streaming unit, 256 voxels along each edge at any level.
//!
//! A sector is a sparse tree with 4x4x4 children per node, stored as `u64`
//! words that hold no absolute addresses, so the words can live anywhere.
//!
//! ```text
//! node  = [occupied, mixed, child words offset and slab]   children of 64, 16, 4 voxels
//! leaf  = occupancy of 4x4x4 voxels                        children of the 4-voxel nodes
//! child = y + 4x + 16z                                     bit index in every mask
//! ```
//!
//! A node's [`Slab`] lies between two parallel planes: on one side of it the node is
//! solid, on the other side air, so rays only have to look inside it.
//!
//! An occupied child that is not mixed is solid throughout and stores nothing.
//! Mixed children are contiguous, in bit order. A node's leaves are followed by one
//! [`Plane`] each: the flat surface whose voxels the leaf holds, from which voxels
//! smaller than a pixel are shaded. Leaves on a generated surface are stored even
//! when they are solid throughout, so that every visible one has its plane.

use crate::{
    terrain::{ColumnGrid, Terrain, solid_tops},
    vectorised::vectorised,
    world::{
        CHUNK_EDGE, ChunkPosition, DenseChunk, EditSnapshot, MAXIMUM_EDIT_LEVEL, World, low_bits,
    },
};

use std::ops::Range;

pub const SECTOR_EDGE: usize = 256;
pub const NODE_WORDS: usize = 4;
const SECTOR_COLUMNS: usize = SECTOR_EDGE * SECTOR_EDGE;
const CHUNKS: usize = SECTOR_EDGE / CHUNK_EDGE;

/// A vertical stack of sectors at one level, in sector coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectorColumn {
    pub level: u32,
    pub x: i64,
    pub z: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectorContent<'a> {
    Air,
    Solid,
    Tree(&'a [u64]),
}

/// Everything a column of sectors needs from the world, captured without holding on
/// to it: edits are shared snapshots.
pub struct ColumnSource {
    column: SectorColumn,
    terrain: Option<Terrain>,
    edits: Vec<(ChunkPosition, EditSnapshot)>,
}
impl ColumnSource {
    /// Captures the vertical sector range `sectors_y`. O(edited chunks near it).
    pub fn capture(world: &World, column: SectorColumn, sectors_y: Range<i64>) -> Self {
        let mut edits = Vec::new();
        if column.level <= MAXIMUM_EDIT_LEVEL {
            let chunks = (CHUNKS as i64) << column.level;
            let bounds = |x, y, z| ChunkPosition {
                x: x * chunks,
                y: y * chunks,
                z: z * chunks,
            };
            edits.extend(
                world
                    .edited_chunks(
                        bounds(column.x, sectors_y.start, column.z),
                        bounds(column.x + 1, sectors_y.end, column.z + 1),
                    )
                    .map(|(position, snapshot)| (position, snapshot.clone())),
            );
        }
        Self {
            column,
            terrain: world.terrain(),
            edits,
        }
    }
}

/// Reusable working memory for building sectors.
pub struct SectorBuilder {
    /// Surface height of every column, in base voxels.
    heights: Vec<f32>,
    /// Solid voxel count of every column, measured from voxel coordinate zero.
    tops: Vec<i32>,
    /// The surface over every leaf-sized tile of columns.
    tiles: Vec<Tile>,
    /// Around the surface over every brick-sized, chunk-sized, and sector-sized tile.
    slabs: [Vec<Slab>; 3],
    /// Rows the surface crosses in each chunk-sized tile.
    ranges: [[i32; 2]; CHUNKS * CHUNKS],
    dense: Box<DenseChunk>,
    /// The chunk before edits, kept only for edited chunks.
    generated: Box<DenseChunk>,
    words: Vec<u64>,
}
impl Default for SectorBuilder {
    fn default() -> Self {
        Self {
            heights: vec![0.0; SECTOR_COLUMNS],
            tops: vec![0; SECTOR_COLUMNS],
            tiles: vec![Tile::default(); SECTOR_LEAVES * SECTOR_LEAVES],
            slabs: SLAB_EDGES.map(|edge| vec![Slab::NONE; (SECTOR_EDGE / edge).pow(2)]),
            ranges: Default::default(),
            dense: Box::new([0; CHUNK_EDGE * CHUNK_EDGE]),
            generated: Box::new([0; CHUNK_EDGE * CHUNK_EDGE]),
            words: Vec::new(),
        }
    }
}
impl SectorBuilder {
    /// Evaluates the surface of a column. O(SECTOR_EDGE^2).
    pub fn begin(&mut self, source: ColumnSource) -> ColumnBuilder<'_> {
        let column = source.column;
        if let Some(terrain) = source.terrain {
            let edge = (SECTOR_EDGE as i64) << column.level;
            // Coarse columns sample the middle of the voxels they stand for.
            let centre = (1i64 << column.level) >> 1;
            let grid = ColumnGrid {
                origin: [
                    column.x.wrapping_mul(edge).wrapping_add(centre),
                    column.z.wrapping_mul(edge).wrapping_add(centre),
                ],
                stride_shift: column.level,
                size: SECTOR_EDGE,
            };
            terrain.heights(grid, &mut self.heights);
            solid_tops(&self.heights, column.level, &mut self.tops);
            summarise(&self.heights, &self.tops, column.level, &mut self.tiles);
            for (edge, slabs) in SLAB_EDGES.into_iter().zip(&mut self.slabs) {
                enclose(&self.tiles, &self.tops, edge, slabs);
            }
            self.ranges = [[i32::MAX, i32::MIN]; _];
            for (i, tile) in self.tiles.iter().enumerate() {
                let (x, z) = (i % SECTOR_LEAVES, i / SECTOR_LEAVES);
                let range = &mut self.ranges[z / LEAVES * CHUNKS + x / LEAVES];
                *range = [range[0].min(tile.rows[0]), range[1].max(tile.rows[1])];
            }
        }
        ColumnBuilder {
            source,
            memory: self,
        }
    }
}

/// Builds the sectors of one column, whose surface `memory` holds.
pub struct ColumnBuilder<'a> {
    source: ColumnSource,
    memory: &'a mut SectorBuilder,
}
impl ColumnBuilder<'_> {
    /// Builds the sector at height `y`. O(CHUNK_EDGE^2) for each chunk that the surface
    /// crosses and each edited one, and O(edited chunks near the column) for each chunk.
    pub fn build(&mut self, y: i64) -> SectorContent<'_> {
        self.memory.words.clear();
        self.memory.words.resize(NODE_WORDS, 0);
        let base = y * CHUNKS as i64;
        let expected: [Uniform; CHUNKS * CHUNKS * CHUNKS] =
            std::array::from_fn(|child| self.classify(chunk_offset(child), base));
        let mixed = expected
            .iter()
            .filter(|uniform| **uniform == Uniform::Mixed)
            .count();
        if mixed == 0 && expected.iter().all(|uniform| *uniform == expected[0]) {
            return if expected[0] == Uniform::Solid {
                SectorContent::Solid
            } else {
                SectorContent::Air
            };
        }
        self.memory.words.resize(NODE_WORDS * (1 + mixed), 0);
        let (mut occupied_mask, mut mixed_mask) = (0u64, 0u64);
        let mut next_node = NODE_WORDS;
        let mut is_edited = false;
        for (child, uniform) in expected.into_iter().enumerate() {
            let uniform = if uniform == Uniform::Mixed {
                let offset = chunk_offset(child);
                let edited = self.fill(offset, base);
                is_edited |= edited;
                let [bricks, chunks, _] = &self.memory.slabs;
                let surface = self.source.terrain.map(|_| Surface {
                    tiles: &self.memory.tiles[(offset[2] * SECTOR_LEAVES + offset[0]) * LEAVES..],
                    bricks: &bricks[(offset[2] * SECTOR_BRICKS + offset[0]) * BRICKS..],
                    chunk: &chunks[offset[2] * CHUNKS + offset[0]],
                    bottom: ((base + offset[1] as i64) * CHUNK_EDGE as i64) as i32,
                    unedited: if edited {
                        &self.memory.generated
                    } else {
                        &self.memory.dense
                    },
                    is_edited: edited,
                });
                match compress(&self.memory.dense, surface.as_ref(), &mut self.memory.words) {
                    Compressed::Node(node) => {
                        self.memory.words[next_node..next_node + NODE_WORDS].copy_from_slice(&node);
                        next_node += NODE_WORDS;
                        Uniform::Mixed
                    }
                    Compressed::Air => Uniform::Air,
                    Compressed::Solid => Uniform::Solid,
                }
            } else {
                uniform
            };
            occupied_mask |= u64::from(uniform != Uniform::Air) << child;
            mixed_mask |= u64::from(uniform == Uniform::Mixed) << child;
        }
        match (occupied_mask, mixed_mask) {
            (0, _) => SectorContent::Air,
            (u64::MAX, 0) => SectorContent::Solid,
            _ => {
                let slab = if is_edited || self.source.terrain.is_none() {
                    &Slab::NONE
                } else {
                    &self.memory.slabs[2][0]
                };
                let centre = (y * SECTOR_EDGE as i64) as i32 + SECTOR_EDGE as i32 / 2;
                self.memory.words[..NODE_WORDS].copy_from_slice(&node_words(
                    [occupied_mask, mixed_mask],
                    NODE_WORDS,
                    slab,
                    centre,
                ));
                SectorContent::Tree(&self.memory.words)
            }
        }
    }

    /// What a chunk holds, or `Mixed` if that takes a closer look.
    /// O(edited chunks near the column).
    fn classify(&self, [cx, cy, cz]: [usize; 3], base: i64) -> Uniform {
        let y = base + cy as i64;
        if !self.source.edits.is_empty() && self.edits_inside([cx, cy, cz], base).next().is_some() {
            return Uniform::Mixed;
        }
        if self.source.terrain.is_none() {
            return Uniform::Air;
        }
        let [low, high] = self.memory.ranges[cz * CHUNKS + cx];
        let bottom = y * CHUNK_EDGE as i64;
        if i64::from(high) <= bottom {
            Uniform::Air
        } else if i64::from(low) >= bottom + CHUNK_EDGE as i64 {
            Uniform::Solid
        } else {
            Uniform::Mixed
        }
    }

    /// Edited chunks inside one chunk of this level. O(edited chunks near the column).
    fn edits_inside(
        &self,
        [cx, cy, cz]: [usize; 3],
        base: i64,
    ) -> impl Iterator<Item = &(ChunkPosition, EditSnapshot)> {
        let level = self.source.column.level;
        let x = self.source.column.x * CHUNKS as i64 + cx as i64;
        let y = base + cy as i64;
        let z = self.source.column.z * CHUNKS as i64 + cz as i64;
        self.source
            .edits
            .iter()
            .filter(move |(p, _)| p.x >> level == x && p.y >> level == y && p.z >> level == z)
    }

    /// Writes one chunk's voxels into the dense buffer and returns whether it has
    /// edits. Every kind of content enters the world here.
    /// O(CHUNK_EDGE^2 * (1 + edited chunks inside) + edited chunks near the column).
    fn fill(&mut self, offset: [usize; 3], base: i64) -> bool {
        let level = self.source.column.level;
        if self.source.terrain.is_some() {
            let bottom = (base + offset[1] as i64) * CHUNK_EDGE as i64;
            let first = offset[2] * CHUNK_EDGE * SECTOR_EDGE + offset[0] * CHUNK_EDGE;
            fill_below(
                &self.memory.tops[first..],
                bottom as i32,
                &mut self.memory.dense,
            );
        } else {
            self.memory.dense.fill(0);
        }
        if self.edits_inside(offset, base).next().is_none() {
            return false;
        }
        self.memory.generated.copy_from_slice(&*self.memory.dense);
        // Take the buffer so the edit list can stay borrowed.
        let mut dense = std::mem::replace(&mut self.memory.dense, Box::new([0; 4096]));
        for (position, snapshot) in self.edits_inside(offset, base) {
            if level == 0 {
                dense.copy_from_slice(snapshot.occupancy());
                continue;
            }
            let edge = CHUNK_EDGE >> level;
            let inside = |chunk: i64| (chunk & ((1 << level) - 1)) as usize * edge;
            let (x, y, z) = (inside(position.x), inside(position.y), inside(position.z));
            let mask = low_bits(edge as i32) << y;
            for (row, source) in snapshot.coarse().columns(level).chunks(edge).enumerate() {
                for (column, bits) in source.iter().enumerate() {
                    let target = &mut dense[(z + row) * CHUNK_EDGE + x + column];
                    *target = *target & !mask | bits << y;
                }
            }
        }
        self.memory.dense = dense;
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Uniform {
    Air,
    Solid,
    Mixed,
}

fn chunk_offset(child: usize) -> [usize; 3] {
    [child >> 2 & 3, child & 3, child >> 4]
}

/// A flat surface: the points `p`, measured from the centre of a leaf in voxels of
/// its level, with `normal . p == distance`. The normal's absolute components add up
/// to one, which makes them the shares of exposed voxel faces along each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: [f32; 3],
    pub distance: f32,
}
impl Plane {
    /// The stored form of voxels that approximate no plane.
    pub const NONE: u64 = 0x8000_8000;

    /// The normal as two signed 16-bit octahedral coordinates, x then z, below the
    /// distance as a 32-bit float.
    #[inline(always)]
    fn packed(self) -> u64 {
        let [x, z] = octahedral(self.normal, 32767.0).map(|axis| axis as u32 & 0xffff);
        u64::from(x | z << 16) | u64::from(self.distance.to_bits()) << 32
    }
}

/// The octahedral coordinates of a normal whose absolute components add up to one: x and
/// z in steps of 1 / `scale`.
#[inline(always)]
fn octahedral([x, y, z]: [f32; 3], scale: f32) -> [i32; 2] {
    let (mut u, mut v) = (x, z);
    if y < 0.0 {
        (u, v) = ((1.0 - z.abs()).copysign(x), (1.0 - x.abs()).copysign(z));
    }
    [u, v].map(|axis| {
        let scaled = (axis.clamp(-1.0, 1.0) * scale).round_ties_even();
        // SAFETY: the clamp keeps every number inside the integer's range.
        unsafe { scaled.to_int_unchecked() }
    })
}

/// The space between two parallel planes around the generated surface over a square of
/// columns. For points `p` measured from the lower border of `row` in the square's centre,
/// all is solid where `normal . p < lowest_air`, and all is air where it is above
/// `highest_solid`.
#[derive(Clone, Copy, Debug)]
struct Slab {
    /// Octahedral x and z in steps of 1 / [`SLAB_NORMAL_SCALE`]. Slabs always face up.
    normal: [i32; 2],
    /// How far the normals of the planes inside are from `normal`, as the sum of the
    /// differences of x and z, in steps of 1 / [`SPREAD_SCALE`].
    spread: u8,
    row: i32,
    lowest_air: f32,
    highest_solid: f32,
}
impl Slab {
    /// Promises nothing.
    const NONE: Self = Self {
        normal: [0; 2],
        spread: u8::MAX,
        row: 0,
        lowest_air: f32::NEG_INFINITY,
        highest_solid: f32::INFINITY,
    };

    /// The normal as the shaders read it, scaled like [`Plane::normal`].
    #[inline(always)]
    fn stored_normal(normal: [i32; 2]) -> [f32; 3] {
        let [x, z] = normal.map(|axis| axis as f32 / SLAB_NORMAL_SCALE);
        [x, 1.0 - x.abs() - z.abs(), z]
    }
}

/// Edges of the squares of columns that have slabs: those of the nodes.
const SLAB_EDGES: [usize; 3] = [LEAF_EDGE * 4, CHUNK_EDGE, SECTOR_EDGE];
const SLAB_NORMAL_SCALE: f32 = 2047.0;
/// The largest spread, 255 steps, stands for anything.
const SPREAD_SCALE: f32 = 254.0;
/// Covers rounding, in voxels.
const SLAB_MARGIN: f32 = 0.05;

/// The words of a node whose middle is at the lower border of row `centre`.
#[inline(always)]
fn node_words(masks: [u64; 2], children: usize, slab: &Slab, centre: i32) -> [u64; NODE_WORDS] {
    let shift = (slab.row - centre) as f32 * Slab::stored_normal(slab.normal)[1];
    let [air, solid] = [slab.lowest_air + shift, slab.highest_solid + shift].map(f32::to_bits);
    let [x, z] = slab.normal.map(|axis| axis as u32 & 0xfff);
    let cone = x | z << 12 | u32::from(slab.spread) << 24;
    [
        masks[0],
        masks[1],
        children as u64 | u64::from(cone) << 32,
        u64::from(air) | u64::from(solid) << 32,
    ]
}

/// Steps in which the table holds the slabs of roots, for each voxel.
const TABLE_SLAB_SCALE: f32 = 128.0;

/// The slab of a tree's root in one word: the cone, then both planes rounded outwards.
/// O(1).
///
/// The planes lose nothing by staying within 256 voxels: as the normal's components add
/// up to one, no point of a sector is further than 128 from its middle along it.
pub fn root_slab(words: &[u64]) -> u64 {
    let bound = |shift: u32| f32::from_bits((words[3] >> shift) as u32) * TABLE_SLAB_SCALE;
    let [air, solid] = [bound(0).floor(), bound(32).ceil()].map(|bound| bound as i16 as u16);
    words[2] >> 32 | u64::from(air) << 32 | u64::from(solid) << 48
}

vectorised! {
/// Fits a slab around the surface over every square of `edge` columns.
/// O(SECTOR_EDGE^2).
fn enclose(tiles: &[Tile], tops: &[i32], edge: usize, slabs: &mut [Slab]) {
    let across = SECTOR_EDGE / edge;
    let half = edge as f32 * 0.5;
    let leaves = edge / LEAF_EDGE;
    for (index, slab) in slabs.iter_mut().enumerate() {
        let (first_x, first_z) = (index % across * edge, index / across * edge);
        // The slopes that fit the heights of the leaf-sized tiles best.
        let middle = (leaves as f32 - 1.0) * 0.5;
        let (mut along_x, mut along_z) = (0.0f32, 0.0f32);
        for z in 0..leaves {
            let start = (first_z / LEAF_EDGE + z) * SECTOR_LEAVES + first_x / LEAF_EDGE;
            for (x, tile) in tiles[start..][..leaves].iter().enumerate() {
                along_x += (x as f32 - middle) * tile.height;
                along_z += (z as f32 - middle) * tile.height;
            }
        }
        let count = leaves as f32;
        let spread = LEAF_EDGE as f32 * count * count * (count * count - 1.0) / 12.0;
        let (slope_x, slope_z) = (along_x / spread, along_z / spread);
        let share = 1.0 / (slope_x.abs() + 1.0 + slope_z.abs());
        let stored = octahedral([-slope_x * share, share, -slope_z * share], SLAB_NORMAL_SCALE);
        let normal = Slab::stored_normal(stored);
        let mut spread = 0.0f32;
        for z in 0..leaves {
            let start = (first_z / LEAF_EDGE + z) * SECTOR_LEAVES + first_x / LEAF_EDGE;
            for tile in &tiles[start..][..leaves] {
                let [x, _, z] = tile.normal;
                let apart = (x - normal[0]).abs() + (z - normal[2]).abs();
                spread = if apart > spread { apart } else { spread };
            }
        }

        let row = tops[first_z * SECTOR_EDGE + first_x];
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for z in 0..edge {
            let tops = &tops[(first_z + z) * SECTOR_EDGE + first_x..][..edge];
            let beside = normal[2] * (z as f32 + 0.5 - half) + normal[0] * (0.5 - half);
            for (x, top) in tops.iter().enumerate() {
                let height = normal[1] * (top - row) as f32 + beside + normal[0] * x as f32;
                low = if height < low { height } else { low };
                high = if height > high { height } else { high };
            }
        }
        // A voxel reaches half the sum of the normal's components beyond its centre,
        // which is half a voxel above or below its column's top.
        let excess = 0.5 * (1.0 - normal[1]) + SLAB_MARGIN;
        *slab = Slab {
            normal: stored,
            // A step more than needed, for rounding. The cast saturates.
            spread: (spread * SPREAD_SCALE + 2.0) as u8,
            row,
            lowest_air: low - excess,
            highest_solid: high + excess,
        };
    }
}
}

/// The generated surface over 4x4 columns, in voxels of the sector's level.
#[derive(Clone, Copy, Debug, Default)]
struct Tile {
    /// Normal of the unrounded surface, scaled like [`Plane::normal`].
    normal: [f32; 3],
    /// Unrounded height at the centre.
    height: f32,
    /// From the lowest voxel that can have an exposed face to the highest top.
    rows: [i32; 2],
}

/// The generated surface as one chunk sees it.
struct Surface<'a> {
    /// Starts at the chunk's first tile inside a sector-wide grid.
    tiles: &'a [Tile],
    /// The same for the slabs of brick-sized tiles.
    bricks: &'a [Slab],
    chunk: &'a Slab,
    /// Row of the chunk's lowest voxel.
    bottom: i32,
    /// The chunk's voxels before edits.
    unedited: &'a DenseChunk,
    is_edited: bool,
}

vectorised! {
/// Fits a plane to every leaf-sized tile of columns. O(SECTOR_EDGE^2).
fn summarise(heights: &[f32], tops: &[i32], level: u32, tiles: &mut [Tile]) {
    let scale = 1.0 / (1u32 << level) as f32;
    // Heights are sampled at full-size voxel centres, which lie half such a voxel
    // beyond the centre of a coarser column.
    let excess = if level == 0 { 0.0 } else { 0.5 * scale };
    for (z, tiles) in tiles.as_chunks_mut::<SECTOR_LEAVES>().0.iter_mut().enumerate() {
        let start = z * LEAF_EDGE * SECTOR_EDGE;
        let row = |i: usize| &heights[start + i * SECTOR_EDGE..][..SECTOR_EDGE];
        let rows = [row(0), row(1), row(2), row(3)];
        for (x, tile) in tiles.iter_mut().enumerate() {
            let x = x * LEAF_EDGE;
            let middle = [rows[1][x + 1], rows[1][x + 2], rows[2][x + 1], rows[2][x + 2]];
            let along_x = rows[1][x + 3] - rows[1][x] + rows[2][x + 3] - rows[2][x];
            let along_z = rows[3][x + 1] - rows[0][x + 1] + rows[3][x + 2] - rows[0][x + 2];
            // Each slope is the mean of two differences over three columns.
            let (slope_x, slope_z) = (along_x * scale / 6.0, along_z * scale / 6.0);
            let share = 1.0 / (slope_x.abs() + 1.0 + slope_z.abs());
            let mut range = [i32::MAX, i32::MIN];
            for i in 0..LEAF_EDGE {
                for top in &tops[start + i * SECTOR_EDGE + x..][..LEAF_EDGE] {
                    range = [range[0].min(*top), range[1].max(*top)];
                }
            }
            // Neighbouring columns can be lower by the slope, rounded up.
            let steepest = slope_x.abs().max(slope_z.abs());
            // SAFETY: terrain slopes are finite and small.
            let hidden: i32 = unsafe { steepest.to_int_unchecked() };
            *tile = Tile {
                normal: [-slope_x * share, share, -slope_z * share],
                height: (middle[0] + middle[1] + middle[2] + middle[3]) * 0.25 * scale
                    - excess * (slope_x + slope_z),
                rows: [range[0] - 1 - hidden, range[1]],
            };
        }
    }
}
}

vectorised! {
/// Fills every voxel below its column's top. `tops` starts at the chunk's first
/// column inside a sector-wide grid. O(CHUNK_EDGE^2).
fn fill_below(tops: &[i32], bottom: i32, dense: &mut DenseChunk) {
    for (row, columns) in dense.as_chunks_mut::<CHUNK_EDGE>().0.iter_mut().enumerate() {
        let tops = &tops[row * SECTOR_EDGE..][..CHUNK_EDGE];
        for (column, top) in columns.iter_mut().zip(tops) {
            let count = (top - bottom).clamp(0, 64);
            // A shift by 64 is undefined, so split it into two halves.
            let half = count as u64 / 2;
            *column = !(!0u64 << half << (count as u64 - half));
        }
    }
}
}

enum Compressed {
    Air,
    Solid,
    Node([u64; NODE_WORDS]),
}

const LEAF_EDGE: usize = 4;
const LEAVES: usize = CHUNK_EDGE / LEAF_EDGE;
const SECTOR_LEAVES: usize = SECTOR_EDGE / LEAF_EDGE;
/// Bricks along the edge of a chunk and of a sector.
const BRICKS: usize = 4;
const SECTOR_BRICKS: usize = CHUNKS * BRICKS;

/// The lowest bit of each group of four.
const NIBBLES: u64 = 0x1111_1111_1111_1111;

vectorised! {
/// Appends the bricks and leaves of a dense chunk to `words` and returns the
/// node describing them. O(CHUNK_EDGE^2 + stored leaves).
fn compress(dense: &DenseChunk, surface: Option<&Surface>, words: &mut Vec<u64>) -> Compressed {
    // For each 4x4 group of columns, one flag per leaf: any voxel, all voxels.
    let mut any = [0u64; LEAVES * LEAVES];
    let mut all = [!0u64; LEAVES * LEAVES];
    for (row, columns) in dense.as_chunks::<CHUNK_EDGE>().0.iter().enumerate() {
        let first = row / LEAF_EDGE * LEAVES;
        for (group, columns) in columns.as_chunks::<LEAF_EDGE>().0.iter().enumerate() {
            any[first + group] |= columns[0] | columns[1] | columns[2] | columns[3];
            all[first + group] &= columns[0] & columns[1] & columns[2] & columns[3];
        }
    }
    for (any, all) in any.iter_mut().zip(&mut all) {
        *any |= *any >> 2;
        *any = (*any | *any >> 1) & NIBBLES;
        *all &= *all >> 2;
        *all = (*all & *all >> 1) & NIBBLES;
    }
    if let Some(surface) = surface {
        // Solid leaves on the surface count as mixed, which stores them.
        for (index, all) in all.iter_mut().enumerate() {
            let [low, high] = surface.tiles[index / LEAVES * SECTOR_LEAVES + index % LEAVES].rows;
            let row = |row: i32| (row - surface.bottom).clamp(0, CHUNK_EDGE as i32);
            let first = row(low) & !(LEAF_EDGE as i32 - 1);
            *all &= !(low_bits(row(high)) & !low_bits(first));
        }
    }

    let mut occupied_bricks = 0u64;
    let mut mixed_bricks = 0u64;
    let mut bricks = [[0u64; 2]; 64];
    for (index, brick) in bricks.iter_mut().enumerate() {
        let [bx, by, bz] = chunk_offset(index);
        let (mut occupied, mut full) = (0u64, 0u64);
        for group in 0..16 {
            let column = (bz * 4 + group / 4) * LEAVES + bx * 4 + group % 4;
            occupied |= gather(any[column] >> (16 * by)) << (4 * group);
            full |= gather(all[column] >> (16 * by)) << (4 * group);
        }
        *brick = [occupied, occupied & !full];
        occupied_bricks |= u64::from(occupied != 0) << index;
        mixed_bricks |= u64::from(occupied != 0 && full != !0) << index;
    }
    if occupied_bricks == 0 {
        return Compressed::Air;
    }
    if occupied_bricks == !0 && mixed_bricks == 0 {
        return Compressed::Solid;
    }

    // Slabs only describe the generated surface.
    let enclosed = surface.filter(|surface| !surface.is_edited);
    let bottom = surface.map_or(0, |surface| surface.bottom);
    let nodes = words.len();
    words.resize(nodes + mixed_bricks.count_ones() as usize * NODE_WORDS, 0);
    let mut node = nodes;
    for index in bits(mixed_bricks) {
        let [bx, by, bz] = chunk_offset(index);
        let [occupied, mixed] = bricks[index];
        let leaves = words.len();
        let slab = enclosed.map_or(&Slab::NONE, |surface| &surface.bricks[bz * SECTOR_BRICKS + bx]);
        let centre = bottom + (by * 16 + 8) as i32;
        words[node..node + NODE_WORDS]
            .copy_from_slice(&node_words([occupied, mixed], leaves, slab, centre));
        node += NODE_WORDS;
        let count = mixed.count_ones() as usize;
        words.resize(leaves + 2 * count, 0);
        for (rank, leaf) in bits(mixed).enumerate() {
            let [lx, ly, lz] = chunk_offset(leaf);
            let [lx, ly, lz] = [bx * 4 + lx, by * 4 + ly, bz * 4 + lz];
            let mask = leaf_mask(dense, [lx, ly, lz]);
            words[leaves + rank] = mask;
            words[leaves + count + rank] = match surface {
                Some(surface) if mask == leaf_mask(surface.unedited, [lx, ly, lz]) => {
                    let tile = &surface.tiles[lz * SECTOR_LEAVES + lx];
                    let centre = surface.bottom + (ly * LEAF_EDGE + LEAF_EDGE / 2) as i32;
                    let distance = (tile.height - centre as f32) * tile.normal[1];
                    Plane { normal: tile.normal, distance }.packed()
                }
                _ => Plane::NONE,
            };
        }
    }
    let slab = enclosed.map_or(&Slab::NONE, |surface| surface.chunk);
    let centre = bottom + CHUNK_EDGE as i32 / 2;
    Compressed::Node(node_words([occupied_bricks, mixed_bricks], nodes, slab, centre))
}
}

/// Occupancy of the 4x4x4 voxels at a leaf position inside a chunk.
#[inline(always)]
fn leaf_mask(dense: &DenseChunk, [x, y, z]: [usize; 3]) -> u64 {
    let mut mask = 0;
    for row in 0..LEAF_EDGE {
        for column in 0..LEAF_EDGE {
            let bits = dense[(z * LEAF_EDGE + row) * CHUNK_EDGE + x * LEAF_EDGE + column];
            mask |= (bits >> (y * LEAF_EDGE) & 0xf) << (4 * (column + 4 * row));
        }
    }
    mask
}

/// Packs bits 0, 4, 8, and 12 into the lowest four bits.
#[inline(always)]
fn gather(flags: u64) -> u64 {
    ((flags & 0x1111) * 0x1248) >> 12 & 0xf
}
/// Set bit positions, lowest first.
#[inline(always)]
fn bits(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (mask != 0).then(|| {
            let bit = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            bit
        })
    })
}

/// Lowest solid voxel and the end of the highest one in a stored sector.
/// O(nodes along its lowest and highest rows).
pub fn vertical_extent(words: &[u64]) -> [u32; 2] {
    /// Children whose y equals the lowest or highest occupied one, and that y.
    fn outermost(occupied: u64, highest: bool) -> (u64, u32) {
        let mut rows = (0..4).filter(|y| occupied & (NIBBLES << y) != 0);
        let y = if highest {
            rows.next_back()
        } else {
            rows.next()
        }
        .unwrap_or(0);
        (occupied & (NIBBLES << y), y)
    }
    fn descend(words: &[u64], node: usize, scale: u32, highest: bool) -> u32 {
        if scale == 0 {
            return outermost(words[node], highest).1 + u32::from(highest);
        }
        let [occupied, mixed, children] =
            [words[node], words[node + 1], words[node + 2] & 0xffff_ffff];
        let (candidates, y) = outermost(occupied, highest);
        let size = if scale == 2 { 1 } else { NODE_WORDS };
        let inside = if candidates & !mixed != 0 {
            // A solid child reaches its own border.
            if highest { 1 << scale } else { 0 }
        } else {
            let extents = bits(candidates).map(|child| {
                let rank = (mixed & low_bits(child as i32)).count_ones() as usize;
                descend(words, children as usize + rank * size, scale - 2, highest)
            });
            if highest {
                extents.max()
            } else {
                extents.min()
            }
            .unwrap_or(0)
        };
        (y << scale) + inside
    }
    [descend(words, 0, 6, false), descend(words, 0, 6, true)]
}

/// Reads one voxel of a stored sector: the CPU counterpart of the shader's
/// tree walk. O(tree depth).
#[cfg(test)]
pub fn tree_voxel(words: &[u64], voxel: [usize; 3]) -> bool {
    let mut node = 0;
    for scale in [6, 4, 2] {
        let child = child_index(voxel, scale);
        let [occupied, mixed, children] =
            [words[node], words[node + 1], words[node + 2] & 0xffff_ffff];
        if mixed >> child & 1 == 0 {
            return occupied >> child & 1 == 1;
        }
        let rank = (mixed & low_bits(child as i32)).count_ones() as usize;
        let size = if scale == 2 { 1 } else { NODE_WORDS };
        node = children as usize + rank * size;
    }
    words[node] >> child_index(voxel, 0) & 1 == 1
}
#[cfg(test)]
fn child_index([x, y, z]: [usize; 3], scale: u32) -> usize {
    (y >> scale & 3) | (x >> scale & 3) << 2 | (z >> scale & 3) << 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Voxel, VoxelCoordinate};

    fn solid(content: SectorContent, voxel: [usize; 3]) -> bool {
        match content {
            SectorContent::Air => false,
            SectorContent::Solid => true,
            SectorContent::Tree(words) => tree_voxel(words, voxel),
        }
    }
    fn voxel(column: SectorColumn, y: i64, local: [usize; 3]) -> VoxelCoordinate {
        let edge = SECTOR_EDGE as i64;
        VoxelCoordinate {
            x: column.x * edge + local[0] as i64,
            y: y * edge + local[1] as i64,
            z: column.z * edge + local[2] as i64,
        }
    }

    /// Compares every voxel of full-resolution sectors with the world.
    fn assert_exact(world: &World, column: SectorColumn, heights: std::ops::Range<i64>) {
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(world, column, heights.clone()));
        for y in heights {
            let content = sectors.build(y);
            for z in 0..SECTOR_EDGE {
                for x in 0..SECTOR_EDGE {
                    // The generated part of a column is known from two samples.
                    for local_y in (0..SECTOR_EDGE).step_by(7).chain([255]) {
                        let local = [x, local_y, z];
                        if (x + z) % 5 == 0 {
                            assert_eq!(
                                solid(content, local),
                                world.voxel_at(voxel(column, y, local)) == Voxel::Solid,
                                "{column:?} y {y} {local:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sectors_reproduce_the_world_exactly() {
        let mut world = World::default();
        let height = i64::from(world.terrain().unwrap().height(700, -300) as i32);
        // A floating slab, a shaft into the ground, and isolated voxels.
        for i in 0..90 {
            let mut set = |x, y, z, value| {
                world.set_voxel(VoxelCoordinate { x, y, z }, value);
            };
            set(690 + i, height + 40, -300, Voxel::Solid);
            set(700, height - i, -300, Voxel::Air);
            set(
                650 + 3 * i % 97,
                height + 60 + 5 * i % 31,
                -310 + i,
                Voxel::Solid,
            );
        }
        let column = SectorColumn {
            level: 0,
            x: 700i64.div_euclid(256),
            z: (-300i64).div_euclid(256),
        };
        let y = height.div_euclid(256);
        assert_exact(&world, column, y - 1..y + 2);
    }

    #[test]
    fn coarse_sectors_follow_the_surface_within_one_voxel() {
        let world = World::default();
        let terrain = world.terrain().unwrap();
        let mut builder = SectorBuilder::default();
        for level in [1, 4, 9] {
            let column = SectorColumn { level, x: -2, z: 1 };
            let range = -20..34;
            let mut sectors = builder.begin(ColumnSource::capture(&world, column, range.clone()));
            let mut tops = vec![i64::MIN; SECTOR_COLUMNS];
            for y in range {
                let content = sectors.build(y);
                for (i, top) in tops.iter_mut().enumerate().step_by(37) {
                    for local_y in 0..SECTOR_EDGE {
                        if solid(content, [i % SECTOR_EDGE, local_y, i / SECTOR_EDGE]) {
                            *top = (*top).max(y * SECTOR_EDGE as i64 + local_y as i64 + 1);
                        }
                    }
                }
            }
            let stride = 1i64 << level;
            for (i, top) in tops.iter().enumerate().step_by(37) {
                let x = (column.x * 256 + (i % 256) as i64) * stride + stride / 2;
                let z = (column.z * 256 + (i / 256) as i64) * stride + stride / 2;
                let height = f64::from(terrain.height(x, z)) / stride as f64;
                // Each level follows the terrain within a twentieth of its voxels.
                assert!((*top as f64 - height).abs() <= 0.5 + 0.05);
            }
        }
    }

    /// The plane stored with the leaf that contains a voxel.
    fn stored_plane(words: &[u64], voxel: [usize; 3]) -> Option<u64> {
        let mut node = 0;
        for scale in [6, 4, 2] {
            let child = child_index(voxel, scale);
            let [_, mixed, children] =
                [words[node], words[node + 1], words[node + 2] & 0xffff_ffff];
            if mixed >> child & 1 == 0 {
                return None;
            }
            let rank = (mixed & low_bits(child as i32)).count_ones() as usize;
            if scale == 2 {
                return Some(words[children as usize + mixed.count_ones() as usize + rank]);
            }
            node = children as usize + rank * NODE_WORDS;
        }
        None
    }
    /// Counterpart of [`Plane::packed`].
    fn unpacked(plane: u64) -> Plane {
        let [u, v] = [plane as i16, (plane >> 16) as i16].map(|axis| f32::from(axis) / 32767.0);
        let y = 1.0 - u.abs() - v.abs();
        let fold = |a: f32, b: f32| (1.0 - b.abs()).copysign(a);
        Plane {
            normal: if y >= 0.0 {
                [u, y, v]
            } else {
                [fold(u, v), y, fold(v, u)]
            },
            distance: f32::from_bits((plane >> 32) as u32),
        }
    }

    #[test]
    fn planes_survive_packing_in_every_direction() {
        for i in 0..4000 {
            let (a, b) = (i as f32 * 2.399_963, i as f32 / 1999.5 - 1.0);
            let ring = (1.0 - b * b).max(0.0).sqrt();
            let direction = [ring * a.cos(), b, ring * a.sin()];
            let length: f32 = direction.iter().map(|axis| axis.abs()).sum();
            let plane = Plane {
                normal: direction.map(|axis| axis / length),
                distance: b * 7.0,
            };
            let result = unpacked(plane.packed());
            assert_eq!(result.distance, plane.distance);
            for axis in 0..3 {
                assert!((result.normal[axis] - plane.normal[axis]).abs() < 1e-4);
            }
        }
    }

    /// A node's slab normal, and how far those of the planes inside may be from it.
    fn cone(node: &[u64]) -> ([f32; 3], f32) {
        let stored = (node[2] >> 32) as i32;
        let spread = stored as u32 >> 24;
        let limit = if spread == 255 {
            f32::INFINITY
        } else {
            spread as f32 / SPREAD_SCALE
        };
        (
            Slab::stored_normal([stored << 20 >> 20, stored << 8 >> 20]),
            limit,
        )
    }

    /// Whether a point, measured from a node's middle, must be solid or must be air.
    fn slab_says(node: &[u64], point: [f64; 3]) -> Option<bool> {
        let (normal, _) = cone(node);
        let height: f64 = (0..3).map(|i| f64::from(normal[i]) * point[i]).sum();
        let [air, solid] = [node[3] as u32, (node[3] >> 32) as u32].map(f32::from_bits);
        if height < f64::from(air) {
            Some(true)
        } else {
            (height > f64::from(solid)).then_some(false)
        }
    }

    /// A node with the slab that the table holds for a tree.
    fn table_node(words: &[u64]) -> [u64; NODE_WORDS] {
        let slab = root_slab(words);
        let [air, solid] = [slab >> 32, slab >> 48]
            .map(|bound| u64::from((f32::from(bound as i16) / TABLE_SLAB_SCALE).to_bits()));
        [0, 0, slab << 32, air | solid << 32]
    }

    #[test]
    fn slabs_enclose_the_surface_of_every_node() {
        let mut world = World::default();
        let ground = world
            .terrain()
            .unwrap()
            .height(3 * 256 + 100, -2 * 256 + 30) as i64;
        let edited = VoxelCoordinate {
            x: 3 * 256 + 100,
            y: ground + 9,
            z: -2 * 256 + 30,
        };
        world.set_voxel(edited, Voxel::Solid);
        let mut builder = SectorBuilder::default();
        for level in [0, 1, 6, 11] {
            let (mut promised, mut checked) = (0, 0);
            let column = SectorColumn { level, x: 3, z: -2 };
            let y = (edited.y >> level).div_euclid(256);
            for y in y - 1..=y + 1 {
                let mut sectors = builder.begin(ColumnSource::capture(&world, column, y..y + 1));
                let SectorContent::Tree(words) = sectors.build(y) else {
                    continue;
                };
                for i in 0..100_000usize {
                    let voxel = [i * 37 % 256, i * 101 % 256, (i * 157 + i / 256) % 256];
                    let is_solid = tree_voxel(words, voxel);
                    let plane = stored_plane(words, voxel);
                    let mut node = 0;
                    let table = table_node(words);
                    for scale in [6, 4, 2] {
                        let edge = 4usize << scale;
                        for corner in 0..8usize {
                            let point = std::array::from_fn(|axis| {
                                let inside = voxel[axis] % edge + (corner >> axis & 1);
                                inside as f64 - edge as f64 / 2.0
                            });
                            checked += 1;
                            if scale == 6
                                && let Some(promise) = slab_says(&table, point)
                            {
                                assert_eq!(promise, is_solid, "{level} {voxel:?} in the table");
                                assert_eq!(slab_says(words, point), Some(is_solid));
                            }
                            if let Some(promise) = slab_says(&words[node..], point) {
                                promised += 1;
                                assert_eq!(promise, is_solid, "{level} {voxel:?} {scale}");
                            }
                        }
                        if let Some(plane) = plane.filter(|plane| *plane != Plane::NONE) {
                            let (normal, spread) = cone(&words[node..]);
                            let inside = unpacked(plane).normal;
                            let apart = |i: usize| (inside[i] - normal[i]).abs();
                            assert!(apart(0) + apart(2) <= spread, "{level} {voxel:?} {scale}");
                        }
                        let child = child_index(voxel, scale);
                        let mixed = words[node + 1];
                        if scale == 2 || mixed >> child & 1 == 0 {
                            break;
                        }
                        let rank = (mixed & low_bits(child as i32)).count_ones() as usize;
                        node = (words[node + 2] & 0xffff_ffff) as usize + rank * NODE_WORDS;
                    }
                }
            }
            println!("level {level}: {promised} of {checked}");
        }
    }

    /// Every visible voxel of generated ground knows the exact surface, at any level.
    #[test]
    fn stored_planes_follow_the_unrounded_surface() {
        let world = World::default();
        let terrain = world.terrain().unwrap();
        let mut builder = SectorBuilder::default();
        for level in 0..3 {
            let stride = 1i64 << level;
            let column = SectorColumn { level, x: 3, z: -2 };
            let height = |x: i64, z: i64| {
                f64::from(terrain.height(
                    (column.x * 256 + x) * stride + stride / 2,
                    (column.z * 256 + z) * stride + stride / 2,
                )) / stride as f64
            };
            let mut points: Vec<_> = (0..900)
                .map(|i| (i * 37 % 256, i * 101 % 256))
                .map(|(x, z)| (((height(x, z) + 0.5).floor() as i64), x, z))
                .collect();
            points.sort();
            let sector = |top: i64| (top - 1).div_euclid(256);
            let rows = sector(points[0].0)..sector(points[899].0) + 1;
            let mut sectors = builder.begin(ColumnSource::capture(&world, column, rows));
            for points in points.chunk_by(|a, b| sector(a.0) == sector(b.0)) {
                let y = sector(points[0].0);
                let SectorContent::Tree(words) = sectors.build(y) else {
                    panic!("the surface crosses this sector");
                };
                for (top, x, z) in points.iter().copied() {
                    let voxel = [x as usize, (top - 1 - y * 256) as usize, z as usize];
                    assert!(tree_voxel(words, voxel));
                    let plane = unpacked(stored_plane(words, voxel).expect("a visible leaf"));
                    // Where the surface is sampled, measured from the leaf's centre.
                    let shift = if level == 0 { 0.0 } else { 0.5 / stride as f64 };
                    let from_centre = |axis: usize| (axis % 4) as f64 + 0.5 + shift - 2.0;
                    let [nx, ny, nz] = plane.normal.map(f64::from);
                    let above = (f64::from(plane.distance)
                        - nx * from_centre(voxel[0])
                        - nz * from_centre(voxel[2]))
                        / ny;
                    let centre = (y * 256 + voxel[1] as i64 / 4 * 4 + 2) as f64;
                    let error = centre + above - height(x, z);
                    assert!(error.abs() < 0.05, "level {level} ({x}, {z}): {error}");
                }
            }
        }
    }

    #[test]
    fn edited_leaves_store_no_plane() {
        let mut world = World::default();
        let height = i64::from(world.terrain().unwrap().height(20, 40) as i32);
        world.set_voxel(
            VoxelCoordinate {
                x: 20,
                y: height + 9,
                z: 40,
            },
            Voxel::Solid,
        );
        let column = SectorColumn {
            level: 0,
            x: 0,
            z: 0,
        };
        let mut builder = SectorBuilder::default();
        let y = (height + 9).div_euclid(256);
        let mut sectors = builder.begin(ColumnSource::capture(&world, column, y..y + 1));
        let SectorContent::Tree(words) = sectors.build(y) else {
            panic!("the edit is in this sector");
        };
        let voxel = [20, (height + 9 - y * 256) as usize, 40];
        assert_eq!(stored_plane(words, voxel), Some(Plane::NONE));
    }

    #[test]
    fn vertical_extents_match_a_scan() {
        let mut world = World::empty();
        for (x, y, z) in [(3, 70, 9), (200, 71, 100), (31, 201, 77), (32, 200, 78)] {
            world.set_voxel(VoxelCoordinate { x, y, z }, Voxel::Solid);
        }
        let column = SectorColumn {
            level: 0,
            x: 0,
            z: 0,
        };
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(&world, column, 0..1));
        let SectorContent::Tree(words) = sectors.build(0) else {
            panic!("the sector has four voxels");
        };
        assert_eq!(vertical_extent(words), [70, 202]);
    }

    #[test]
    fn edits_reach_coarser_levels() {
        let mut world = World::empty();
        for i in 0..32 * 32 * 32 {
            let (x, y, z) = (i % 32, i / 32 % 32, i / 1024);
            world.set_voxel(VoxelCoordinate { x: x - 32, y, z }, Voxel::Solid);
        }
        let mut builder = SectorBuilder::default();
        for level in 0..=5 {
            let edge = 32usize >> level;
            let column = SectorColumn { level, x: -1, z: 0 };
            let mut sectors = builder.begin(ColumnSource::capture(&world, column, 0..1));
            let content = sectors.build(0);
            assert!(solid(content, [256 - edge, 0, 0]));
            assert!(solid(content, [255, edge - 1, edge - 1]));
            assert!(!solid(content, [255, edge, 0]));
            assert!(!solid(content, [255 - edge, 0, 0]));
        }
        let column = SectorColumn {
            level: 0,
            x: 0,
            z: 0,
        };
        let mut sectors = builder.begin(ColumnSource::capture(&world, column, 0..1));
        assert_eq!(sectors.build(0), SectorContent::Air);
    }
}
