//! Sectors, the units that are loaded: built from the world, column by column.

use crate::{
    bits::low_bits,
    globe::{Face, Globe, Map},
    placement::{Piece, Placement, pieces},
    pose::{Bounds, Grid},
    surface::{
        LEAF_EDGE, SECTOR_LEAVES, SLAB_EDGES, Slab, Tile, fit_quarters, fit_slabs, fit_tiles,
        lower_sides, mean_heights,
    },
    terrain::{BLOCK_EDGE, Block, CORNERS, Terrain, solid_tops},
    tree::{Compressed, NODE_WORDS, Surface, child_position, compress, node_words},
    vectorised::vectorised,
    world::{CHUNK_EDGE, DenseChunk, EditSnapshot, MAXIMUM_EDIT_LEVEL, SECTOR_EDGE, World},
};

use std::collections::BTreeSet;

const SECTOR_COLUMNS: usize = SECTOR_EDGE * SECTOR_EDGE;
const CHUNKS: usize = SECTOR_EDGE / CHUNK_EDGE;

/// A vertical stack of sectors at one level, in sectors along x and z of a face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SectorColumn {
    pub face: Face,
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

/// An edited chunk, as the sectors of a column show it.
struct Edit {
    /// In chunks above sea level.
    y: i64,
    snapshot: EditSnapshot,
    /// Of its columns at the sectors' level.
    placement: Placement,
}
/// Everything a column of sectors needs from the world, captured without holding on
/// to it: edits are shared snapshots.
pub struct ColumnSource {
    column: SectorColumn,
    terrain: Terrain,
    pieces: Vec<Piece>,
    /// The edited chunks inside each column of chunks, ordered z, x.
    edits: [Vec<Edit>; CHUNKS * CHUNKS],
    /// The chunks of the column's level with edits, from its own lowest chunk along x and z and
    /// from sea level along y, and those in the chunks right beside it.
    changed: BTreeSet<[i64; 3]>,
}
impl ColumnSource {
    /// Captures a column. O(log edited chunks + edited chunks in it and in the four columns beside
    /// it) for each piece of these.
    pub fn capture(world: &World, column: SectorColumn) -> Self {
        let mut edits: [Vec<_>; _] = Default::default();
        let mut changed = BTreeSet::new();
        let level = column.level;
        let map = &Map::around(column.face);
        let globe = world.globe();
        let pieces = pieces(globe, map, level, [column.x, column.z]);
        if level <= MAXIMUM_EDIT_LEVEL && world.is_edited() {
            let shift = level + CHUNKS.trailing_zeros();
            let chunk_edge = CHUNK_EDGE as i64;
            for Piece {
                block, placement, ..
            } in &pieces
            {
                let chunks = world.edited_chunks(block.face, block.position, shift);
                for (position, snapshot) in chunks {
                    let edge = chunk_edge >> level;
                    let inside =
                        [position.x, position.z].map(|axis| axis.rem_euclid(1 << shift) * edge);
                    let placement = placement.part(inside);
                    // Faces are a whole number of chunks wide, so all of it lies in one column
                    // of chunks. Another sector can show that.
                    let chunk = (placement.column([0, 0])).map(|axis| axis.div_euclid(chunk_edge));
                    if let [Ok(x @ 0..CHUNKS), Ok(z @ 0..CHUNKS)] = chunk.map(usize::try_from) {
                        changed.insert([x as i64, position.y >> level, z as i64]);
                        edits[z * CHUNKS + x].push(Edit {
                            y: position.y,
                            snapshot: snapshot.clone(),
                            placement,
                        });
                    }
                }
            }
            changed.extend(changed_beside(world, map, column));
        }
        Self {
            column,
            terrain: world.terrain(),
            pieces,
            edits,
            changed,
        }
    }

    /// Edited chunks inside one chunk of the column's level: the one at an offset from
    /// the chunk row `base`. O(edited chunks above and below it).
    fn edits_inside(&self, [cx, cy, cz]: [usize; 3], base: i64) -> impl Iterator<Item = &Edit> {
        let y = base + cy as i64;
        (self.edits[cz * CHUNKS + cx].iter()).filter(move |edit| edit.y >> self.column.level == y)
    }

    /// Writes the surface height of every column, in base voxels. `block` is working memory
    /// for as many. Only for levels without [`Self::corners`]. O(SECTOR_COLUMNS) for each piece.
    ///
    /// Three faces meet at each corner of the cube, so a quarter around it belongs to none of
    /// them. Nothing there is ever shown. It gets the height of the closest column on the face, so
    /// that it changes neither the slopes beside it nor how deep the sectors go.
    fn heights(&self, block: &mut [f32], heights: &mut [f32]) {
        if let [piece] = &*self.pieces
            && piece.is_whole()
        {
            self.terrain.heights(piece.block, heights);
            return;
        }
        const NOWHERE: f32 = f32::INFINITY;
        heights.fill(NOWHERE);
        for piece in &self.pieces {
            self.terrain.heights(piece.block, block);
            let [xs, zs] = piece.columns.clone();
            for z in zs {
                let row = &block[z as usize * BLOCK_EDGE..];
                let row = &row[xs.start as usize..xs.end as usize];
                // One after the other along x or z of the map, onwards or back.
                let [first, second] = [0, 1].map(|step| {
                    let [x, z] = piece.placement.column([xs.start + step, z]);
                    z * SECTOR_EDGE as i64 + x
                });
                let mut to = first;
                for height in row {
                    heights[to as usize] = *height;
                    to += second - first;
                }
            }
        }
        let column = &self.column;
        let edge = self.terrain.globe().edge >> column.level;
        let last = [column.x, column.z]
            .map(|axis| (edge - 1 - axis * SECTOR_EDGE as i64).clamp(0, SECTOR_EDGE as i64 - 1));
        let last = last.map(|axis| axis as usize);
        for index in 0..heights.len() {
            if heights[index] == NOWHERE {
                let (x, z) = (index % SECTOR_EDGE, index / SECTOR_EDGE);
                heights[index] = heights[z.min(last[1]) * SECTOR_EDGE + x.min(last[0])];
            }
        }
    }
}

impl ColumnSource {
    /// Writes the surface height at every corner of a column, in base voxels. Those beyond the face
    /// are never shown. They get the height of the closest one on it. O(CORNERS^2).
    fn corners(&self, corners: &mut [f32]) {
        let SectorColumn { face, level, x, z } = self.column;
        let position = [x, z];
        let block = Block {
            face,
            level,
            position,
        };
        self.terrain.corners(block, corners);
        let edge = self.terrain.globe().edge >> level;
        let [last_x, last_z] = position
            .map(|axis| (edge - axis * SECTOR_EDGE as i64).min(SECTOR_EDGE as i64) as usize);
        for row in corners
            .as_chunks_mut::<CORNERS>()
            .0
            .iter_mut()
            .take(last_z + 1)
        {
            let height = row[last_x];
            row[last_x..].fill(height);
        }
        let last = last_z * CORNERS;
        for first in (last + CORNERS..corners.len()).step_by(CORNERS) {
            corners.copy_within(last..last + CORNERS, first);
        }
    }
}

/// The edited chunks right beside a column, as [`ColumnSource`] has them. The cost of
/// [`World::edited_chunks`] for each piece of the four columns there.
fn changed_beside(world: &World, map: &Map, column: SectorColumn) -> Vec<[i64; 3]> {
    let level = column.level;
    let shift = level + CHUNKS.trailing_zeros();
    let chunk_edge = CHUNK_EDGE as i64;
    let mut found = Vec::new();
    for [x, z] in [[-1, 0], [1, 0], [0, -1], [0, 1]] {
        let beside = [column.x + x, column.z + z];
        for piece in pieces(world.globe(), map, level, beside) {
            let chunks = world.edited_chunks(piece.block.face, piece.block.position, shift);
            for (position, _) in chunks {
                let inside = [position.x, position.z]
                    .map(|axis| axis.rem_euclid(1 << shift) * (chunk_edge >> level));
                let chunk =
                    (piece.placement.column(inside)).map(|axis| axis.div_euclid(chunk_edge));
                let chunk = [chunk[0] + x * CHUNKS as i64, chunk[1] + z * CHUNKS as i64];
                if chunk.iter().all(|axis| (-1..=CHUNKS as i64).contains(axis)) {
                    found.push([chunk[0], position.y >> level, chunk[1]]);
                }
            }
        }
    }
    found
}

/// Reusable working memory for building sectors.
pub struct SectorBuilder {
    /// Surface height of every column, in base voxels.
    heights: Vec<f32>,
    /// The same for a block of a face, before it is put in its place, or at the corners of all
    /// columns.
    block: Vec<f32>,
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
            block: vec![0.0; CORNERS * CORNERS],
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
    /// Evaluates the surface of a column. O(SECTOR_EDGE^2) for each of its pieces.
    pub fn begin(&mut self, source: ColumnSource) -> ColumnBuilder<'_> {
        let level = source.column.level;
        let is_rough = source.terrain.is_rough(level);
        if is_rough {
            source.corners(&mut self.block);
            mean_heights(&self.block, &mut self.heights);
        } else {
            source.heights(&mut self.block, &mut self.heights);
        }
        solid_tops(&self.heights, level, &mut self.tops);
        let roughness = source.terrain.roughness(level);
        fit_tiles(
            &self.heights,
            &self.tops,
            level,
            &roughness,
            &mut self.tiles,
        );
        if is_rough {
            fit_quarters(&self.block, level, &mut self.tiles);
        }
        lower_sides(&mut self.tiles);
        for (edge, slabs) in SLAB_EDGES.into_iter().zip(&mut self.slabs) {
            fit_slabs(&self.tiles, &self.tops, edge, slabs);
        }
        self.ranges = [[i32::MAX, i32::MIN]; _];
        let leaves = CHUNK_EDGE / LEAF_EDGE;
        for (i, tile) in self.tiles.iter().enumerate() {
            let (x, z) = (i % SECTOR_LEAVES, i / SECTOR_LEAVES);
            let range = &mut self.ranges[z / leaves * CHUNKS + x / leaves];
            *range = [range[0].min(tile.rows[0]), range[1].max(tile.rows[1])];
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
    /// The cells that the sectors are made of.
    pub fn grid(&self) -> Grid {
        Grid {
            globe: self.globe(),
            tile: self.source.column.face.tile(),
            level: self.source.column.level,
        }
    }
    fn globe(&self) -> Globe {
        self.source.terrain.globe()
    }
    /// The lowest column of cells on the face, along x and z.
    pub fn origin(&self) -> [i64; 2] {
        [self.source.column.x, self.source.column.z].map(|axis| axis * SECTOR_EDGE as i64)
    }
    /// The rows with a surface that was generated in chunks above each other, as
    /// [`Tile::rows`] has them. O(1).
    pub fn chunk_surface(&self, [x, z]: [usize; 2]) -> [i32; 2] {
        self.memory.ranges[z * CHUNKS + x]
    }
    /// The same in all of the column. O(1).
    pub fn surface(&self) -> [i32; 2] {
        (self.memory.ranges.iter()).fold([i32::MAX, i32::MIN], |all, rows| {
            [all[0].min(rows[0]), all[1].max(rows[1])]
        })
    }
    /// The heights of all sectors with a surface, from the lowest one up. O(those).
    pub fn rows(&self) -> BTreeSet<i64> {
        let [low, high] = self.surface();
        let sector = |row: i32| i64::from(row).div_euclid(SECTOR_EDGE as i64);
        let mut rows: BTreeSet<_> = (sector(low)..=sector(high - 1)).collect();
        for [_, y, _] in &self.source.changed {
            // What is above and below an edit may be seen because of it.
            rows.extend([y - 1, *y, y + 1].map(|y| y.div_euclid(CHUNKS as i64)));
        }
        rows
    }
    /// Whether a chunk or one right beside it has edits. O(log edited chunks).
    pub fn is_changed(&self, chunk: [i64; 3]) -> bool {
        let changed = &self.source.changed;
        !changed.is_empty()
            && (changed.contains(&chunk)
                || (0..6).any(|side| {
                    let mut beside = chunk;
                    beside[side / 2] += side as i64 % 2 * 2 - 1;
                    changed.contains(&beside)
                }))
    }
    /// The part of the chunks at an x and z that lies on the face. O(1).
    pub fn inside(&self, chunk: [usize; 2]) -> Bounds {
        let edge = self.globe().edge >> self.source.column.level;
        let origin = self.origin();
        let [x, z] = [0, 1].map(|i| {
            let first = origin[i] + (chunk[i] * CHUNK_EDGE) as i64;
            (edge - first).clamp(0, CHUNK_EDGE as i64) as u32
        });
        Bounds {
            least: [0; 3],
            most: [x, CHUNK_EDGE as u32, z],
        }
    }

    /// Builds the sector at height `y`. O(edited chunks above and below) for each of its
    /// chunks, and the cost of [`Self::fill`] for each that the surface crosses or that
    /// has edits.
    pub fn build(&mut self, y: i64) -> SectorContent<'_> {
        let base = y * CHUNKS as i64;
        let expected: [Uniform; CHUNKS * CHUNKS * CHUNKS] =
            std::array::from_fn(|child| self.classify(child_position(child), base));
        let mixed = expected
            .iter()
            .filter(|uniform| **uniform == Uniform::Mixed)
            .count();
        self.memory.words.clear();
        self.memory.words.resize(NODE_WORDS * (1 + mixed), 0);
        let (mut occupied_mask, mut mixed_mask) = (0u64, 0u64);
        let mut next_node = NODE_WORDS;
        let mut is_edited = false;
        for (child, uniform) in expected.into_iter().enumerate() {
            let uniform = if uniform == Uniform::Mixed {
                let offset = child_position(child);
                let edited = self.fill(offset, base);
                is_edited |= edited;
                let before_edits = edited.then_some(&*self.memory.generated);
                let bottom = surface_row((base + offset[1] as i64) * CHUNK_EDGE as i64);
                let place = [offset[0], offset[2]];
                let (tiles, slabs) = (&self.memory.tiles, &self.memory.slabs);
                let surface = Surface::new(tiles, slabs, place, bottom, before_edits);
                match compress(&self.memory.dense, &surface, &mut self.memory.words) {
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
                let slab = if is_edited {
                    &Slab::NONE
                } else {
                    &self.memory.slabs[2][0]
                };
                let centre = surface_row(y * SECTOR_EDGE as i64) + SECTOR_EDGE as i32 / 2;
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
    /// O(edited chunks above and below it).
    fn classify(&self, offset: [usize; 3], base: i64) -> Uniform {
        if self.source.edits_inside(offset, base).next().is_some() {
            return Uniform::Mixed;
        }
        let [low, high] = self.memory.ranges[offset[2] * CHUNKS + offset[0]];
        let bottom = (base + offset[1] as i64) * CHUNK_EDGE as i64;
        if i64::from(high) <= bottom {
            Uniform::Air
        } else if i64::from(low) >= bottom + CHUNK_EDGE as i64 {
            Uniform::Solid
        } else {
            Uniform::Mixed
        }
    }

    /// Writes one chunk's voxels into the dense buffer and returns whether it has
    /// edits. Every kind of content enters the world here.
    /// O(CHUNK_EDGE^2 + edited chunks above and below it), and O((CHUNK_EDGE >> level)^2) for
    /// each edited chunk inside.
    fn fill(&mut self, offset: [usize; 3], base: i64) -> bool {
        let level = self.source.column.level;
        let bottom = (base + offset[1] as i64) * CHUNK_EDGE as i64;
        let first = offset[2] * CHUNK_EDGE * SECTOR_EDGE + offset[0] * CHUNK_EDGE;
        let dense = &mut self.memory.dense;
        fill_below(&self.memory.tops[first..], surface_row(bottom), dense);
        let mut edits = self.source.edits_inside(offset, base).peekable();
        if edits.peek().is_none() {
            return false;
        }
        self.memory.generated.copy_from_slice(&**dense);
        for edit in edits {
            let edge = CHUNK_EDGE >> level;
            let y = (edit.y & ((1 << level) - 1)) as usize * edge;
            let mask = low_bits(edge as u32) << y;
            for (index, bits) in edit.snapshot.columns(level).iter().enumerate() {
                let column = [index % edge, index / edge].map(|axis| axis as i64);
                let [x, z] = (edit.placement.column(column)).map(|axis| axis as usize % CHUNK_EDGE);
                let target = &mut dense[z * CHUNK_EDGE + x];
                *target = *target & !mask | bits << y;
            }
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Uniform {
    Air,
    Solid,
    Mixed,
}

/// A voxel row in the 32 bits that the surface is computed in. The ground is so far from
/// the clamped rows that it does not matter which one it is.
fn surface_row(row: i64) -> i32 {
    row.clamp(-(1 << 30), 1 << 30) as i32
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        globe::Face,
        surface::{Plane, SPREAD_SCALE},
        terrain::Block,
        tree::{child_index, child_offset, tree_voxel},
        world::{SKY, Voxel, VoxelCoordinate},
    };
    use std::ops::Range;

    fn solid(content: SectorContent, voxel: [usize; 3]) -> bool {
        match content {
            SectorContent::Air => false,
            SectorContent::Solid => true,
            SectorContent::Tree(words) => tree_voxel(words, voxel),
        }
    }
    const UP: [f64; 3] = [0.0, 1.0, 0.0];
    fn column(level: u32, [x, z]: [i64; 2]) -> SectorColumn {
        SectorColumn {
            face: Face::of(UP),
            level,
            x,
            z,
        }
    }
    fn at(x: i64, y: i64, z: i64) -> VoxelCoordinate {
        let face = Face::of(UP);
        VoxelCoordinate { face, x, y, z }
    }
    fn height(world: &World, x: i64, z: i64) -> f32 {
        world.terrain().height(Face::of(UP), [x, z])
    }
    fn voxel(column: SectorColumn, y: i64, local: [usize; 3]) -> VoxelCoordinate {
        let edge = SECTOR_EDGE as i64;
        VoxelCoordinate {
            face: Face::of(UP),
            x: column.x * edge + local[0] as i64,
            y: y * edge + local[1] as i64,
            z: column.z * edge + local[2] as i64,
        }
    }

    #[test]
    fn sectors_reproduce_the_world_exactly() {
        let mut world = World::default();
        let height = i64::from(height(&world, 700, 300) as i32);
        let mut edits = Vec::new();
        // A floating slab, a shaft into the ground, and isolated voxels.
        for i in 0..90 {
            let mut set = |x, y, z, value| {
                edits.push([x, y, z]);
                world.set_voxel(at(x, y, z), value);
            };
            set(690 + i, height + 40, 300, Voxel::Solid);
            set(700, height - i, 300, Voxel::Air);
            set(
                650 + 3 * i % 97,
                height + 60 + 5 * i % 31,
                290 + i,
                Voxel::Solid,
            );
        }
        let column = column(0, [700, 300].map(|axis: i64| axis.div_euclid(256)));
        let y = height.div_euclid(256);
        let heights = y - 1..y + 2;
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(&world, column));
        for y in heights {
            let content = sectors.build(y);
            // Columns spread over the sector, then every edit and what is above and below it.
            let sampled = (0..SECTOR_COLUMNS).step_by(211).flat_map(|i| {
                let rows = (0..SECTOR_EDGE).step_by(7).chain([255]);
                rows.map(move |row| voxel(column, y, [i % SECTOR_EDGE, row, i / SECTOR_EDGE]))
            });
            let edited =
                (edits.iter()).flat_map(|[x, y, z]| [y - 1, *y, y + 1].map(|y| at(*x, y, *z)));
            for p in sampled.chain(edited) {
                if [p.x >> 8, p.y >> 8, p.z >> 8] == [column.x, y, column.z] {
                    let local = [p.x, p.y, p.z].map(|axis| (axis & 255) as usize);
                    let expected = world.voxel_at(p) == Voxel::Solid;
                    assert_eq!(solid(content, local), expected, "{p:?}");
                }
            }
        }
    }

    #[test]
    fn coarse_sectors_follow_the_surface_within_one_voxel() {
        let world = World::default();
        let mut builder = SectorBuilder::default();
        for level in [1, 4, 9] {
            let column = column(level, [2, 1]);
            let range = -20..34;
            let mut sectors = builder.begin(ColumnSource::capture(&world, column));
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
                let x = (column.x * 256 + (i % 256) as i64) * stride;
                let z = (column.z * 256 + (i / 256) as i64) * stride;
                // The middle lies between four full-size columns. Rough levels have the mean of
                // their corners.
                let around = if world.terrain().is_rough(level) {
                    [[0, 0], [stride, 0], [0, stride], [stride, stride]]
                } else {
                    let half = stride / 2;
                    [[-1, -1], [0, -1], [-1, 0], [0, 0]].map(|[i, j]| [half + i, half + j])
                };
                let around = around.map(|[i, j]| f64::from(height(&world, x + i, z + j)));
                let height = around.iter().sum::<f64>() / 4.0 / stride as f64;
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
            let mixed = words[node + 1];
            if mixed >> child & 1 == 0 {
                return None;
            }
            node = child_offset(&words[node..], child, scale - 2);
            if scale == 2 {
                return Some(words[node + mixed.count_ones() as usize]);
            }
        }
        None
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

    /// Checks what the slabs of a column's sectors promise, and returns the share of points
    /// near their nodes that they promise something about.
    fn promised_share(world: &World, column: SectorColumn, heights: Range<i64>) -> f64 {
        let (mut promised, mut checked) = (0, 0);
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(world, column));
        for y in heights {
            let SectorContent::Tree(words) = sectors.build(y) else {
                continue;
            };
            for i in 0..50_000usize {
                let voxel = [i * 37 % 256, i * 101 % 256, (i * 157 + i / 256) % 256];
                let is_solid = tree_voxel(words, voxel);
                let plane = stored_plane(words, voxel);
                let mut node = 0;
                for scale in [6, 4, 2] {
                    let place = || format!("{column:?} y {y} {voxel:?} {scale}");
                    let edge = 4usize << scale;
                    for corner in 0..8usize {
                        let point = std::array::from_fn(|axis| {
                            let inside = voxel[axis] % edge + (corner >> axis & 1);
                            inside as f64 - edge as f64 / 2.0
                        });
                        checked += 1;
                        if let Some(promise) = slab_says(&words[node..], point) {
                            promised += 1;
                            assert_eq!(promise, is_solid, "{}", place());
                        }
                    }
                    if let Some(plane) = plane.filter(|plane| *plane != Plane::NONE) {
                        let (normal, spread) = cone(&words[node..]);
                        let inside = Plane::unpacked(plane).normal;
                        let apart = |i: usize| (inside[i] - normal[i]).abs();
                        assert!(apart(0) + apart(2) <= spread, "{}", place());
                    }
                    let child = child_index(voxel, scale);
                    if scale == 2 || words[node + 1] >> child & 1 == 0 {
                        break;
                    }
                    node = child_offset(&words[node..], child, scale - 2);
                }
            }
        }
        f64::from(promised) / f64::from(checked)
    }

    #[test]
    fn slabs_enclose_the_surface_of_every_node() {
        let generated = World::default();
        let ground = height(&generated, 17 * 256 + 100, 2 * 256 + 30) as i64;
        let voxel = at(17 * 256 + 100, ground + 9, 2 * 256 + 30);
        let mut edited = World::default();
        edited.set_voxel(voxel, Voxel::Solid);
        for level in [0, 1, 6, 11] {
            let column = column(level, [17, 2]);
            let y = (voxel.y >> level).div_euclid(256);
            let share = promised_share(&generated, column, y - 1..y + 2);
            assert!(share > 0.9, "level {level}: {share}");
            promised_share(&edited, column, y - 1..y + 2);
        }
    }

    /// Every visible voxel of generated ground knows the exact surface, at any level.
    #[test]
    fn stored_planes_follow_the_unrounded_surface() {
        let world = World::default();
        let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
        let mut builder = SectorBuilder::default();
        for level in 0..3 {
            let column = column(level, [17, 2]);
            let block = Block {
                face: Face::of(UP),
                level,
                position: [column.x, column.z],
            };
            world.terrain().heights(block, &mut heights);
            let height = |x: i64, z: i64| {
                f64::from(heights[z as usize * BLOCK_EDGE + x as usize]) / f64::from(1 << level)
            };
            let mut points: Vec<_> = (0..900)
                .map(|i| (i * 37 % 256, i * 101 % 256))
                .map(|(x, z)| (((height(x, z) + 0.5).floor() as i64), x, z))
                .collect();
            points.sort();
            let sector = |top: i64| (top - 1).div_euclid(256);
            let mut sectors = builder.begin(ColumnSource::capture(&world, column));
            for points in points.chunk_by(|a, b| sector(a.0) == sector(b.0)) {
                let y = sector(points[0].0);
                let SectorContent::Tree(words) = sectors.build(y) else {
                    panic!("the surface crosses this sector");
                };
                for (top, x, z) in points.iter().copied() {
                    let voxel = [x as usize, (top - 1 - y * 256) as usize, z as usize];
                    assert!(tree_voxel(words, voxel));
                    let plane =
                        Plane::unpacked(stored_plane(words, voxel).expect("a visible leaf"));
                    // The middle of the column, measured from the leaf's centre.
                    let from_centre = |axis: usize| (axis % 4) as f64 + 0.5 - 2.0;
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
        let height = i64::from(height(&world, 20, 40) as i32);
        world.set_voxel(at(20, height + 9, 40), Voxel::Solid);
        let column = column(0, [0, 0]);
        let mut builder = SectorBuilder::default();
        let y = (height + 9).div_euclid(256);
        let mut sectors = builder.begin(ColumnSource::capture(&world, column));
        let SectorContent::Tree(words) = sectors.build(y) else {
            panic!("the edit is in this sector");
        };
        let voxel = [20, (height + 9 - y * 256) as usize, 40];
        assert_eq!(stored_plane(words, voxel), Some(Plane::NONE));
    }

    #[test]
    fn edits_far_above_the_ground_bring_no_ground_with_them() {
        let mut world = World::default();
        // On level 1, 2^32 rows above the ground.
        let y = (1 << 33) + height(&world, 20, 40) as i64;
        world.set_voxel(at(20, y, 40), Voxel::Solid);
        let column = column(1, [0, 0]);
        let y = (y >> 1).div_euclid(256);
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(&world, column));
        // The edit covers an eighth of a coarse voxel, which stays air.
        assert_eq!(sectors.build(y), SectorContent::Air);
    }

    #[test]
    fn edits_reach_coarser_levels() {
        let mut world = World::default();
        for i in 0..32 * 32 * 32 {
            let (x, y, z) = (i % 32 + 224, SKY + i / 32 % 32, i / 1024);
            world.set_voxel(at(x, y, z), Voxel::Solid);
        }
        let mut builder = SectorBuilder::default();
        for level in 0..=5 {
            let edge = 32usize >> level;
            let column = column(level, [0, 0]);
            let y = (SKY / 256) >> level;
            let mut sectors = builder.begin(ColumnSource::capture(&world, column));
            let content = sectors.build(y);
            let first = 224 >> level;
            assert!(solid(content, [first, 0, 0]));
            assert!(solid(content, [first + edge - 1, edge - 1, edge - 1]));
            assert!(!solid(content, [first, edge, 0]));
            assert!(!solid(content, [first - 1, 0, 0]));
        }
        let column = column(0, [1, 0]);
        let y = SKY / 256;
        let mut sectors = builder.begin(ColumnSource::capture(&world, column));
        assert_eq!(sectors.build(y), SectorContent::Air);
    }
}
