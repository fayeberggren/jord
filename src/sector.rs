//! Sectors, the units that are loaded: built from the world, column by column.

use crate::{
    bits::low_bits,
    surface::{LEAF_EDGE, SECTOR_LEAVES, SLAB_EDGES, Slab, Tile, fit_slabs, fit_tiles},
    terrain::{ColumnGrid, Terrain, solid_tops},
    tree::{Compressed, NODE_WORDS, Surface, child_position, compress, node_words},
    vectorised::vectorised,
    world::{
        CHUNK_EDGE, ChunkPosition, DenseChunk, EditSnapshot, MAXIMUM_EDIT_LEVEL, SECTOR_EDGE, World,
    },
};

use std::ops::Range;

const SECTOR_COLUMNS: usize = SECTOR_EDGE * SECTOR_EDGE;
const CHUNKS: usize = SECTOR_EDGE / CHUNK_EDGE;

/// A vertical stack of sectors at one level, in sector coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    terrain: Terrain,
    edits: Vec<(ChunkPosition, EditSnapshot)>,
}
impl ColumnSource {
    /// Captures the vertical sector range `sectors_y`.
    /// O(log edited chunks + edited chunks with the column's x, whatever their y and z).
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

    /// Edited chunks inside one chunk of the column's level: the one at an offset from
    /// the chunk row `base`. O(edited chunks near the column).
    fn edits_inside(
        &self,
        [cx, cy, cz]: [usize; 3],
        base: i64,
    ) -> impl Iterator<Item = &(ChunkPosition, EditSnapshot)> {
        let level = self.column.level;
        let x = self.column.x * CHUNKS as i64 + cx as i64;
        let y = base + cy as i64;
        let z = self.column.z * CHUNKS as i64 + cz as i64;
        self.edits
            .iter()
            .filter(move |(p, _)| p.y >> level == y && p.x >> level == x && p.z >> level == z)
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
        source.terrain.heights(grid, &mut self.heights);
        solid_tops(&self.heights, column.level, &mut self.tops);
        fit_tiles(&self.heights, &self.tops, column.level, &mut self.tiles);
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
    /// Builds the sector at height `y`. O(edited chunks near the column) for each of its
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
    /// O(edited chunks near the column).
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
    /// O(CHUNK_EDGE^2 + edited chunks near the column), and O((CHUNK_EDGE >> level)^2) for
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
        for (position, snapshot) in edits {
            let edge = CHUNK_EDGE >> level;
            let inside = |chunk: i64| (chunk & ((1 << level) - 1)) as usize * edge;
            let (x, y, z) = (inside(position.x), inside(position.y), inside(position.z));
            let mask = low_bits(edge as u32) << y;
            for (row, source) in snapshot.columns(level).chunks(edge).enumerate() {
                let target = &mut dense[(z + row) * CHUNK_EDGE + x..][..edge];
                for (column, bits) in target.iter_mut().zip(source) {
                    *column = *column & !mask | bits << y;
                }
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
        surface::{Plane, SPREAD_SCALE},
        tree::{
            TABLE_SLAB_SCALE, child_index, child_offset, root_slab, tree_voxel, vertical_extent,
        },
        world::{SKY, Voxel, VoxelCoordinate},
    };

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

    #[test]
    fn sectors_reproduce_the_world_exactly() {
        let mut world = World::default();
        let height = i64::from(world.terrain().height(700, -300) as i32);
        let mut edits = Vec::new();
        // A floating slab, a shaft into the ground, and isolated voxels.
        for i in 0..90 {
            let mut set = |x, y, z, value| {
                edits.push([x, y, z]);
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
        let heights = y - 1..y + 2;
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(&world, column, heights.clone()));
        for y in heights {
            let content = sectors.build(y);
            // Columns spread over the sector, then every edit and what is above and below it.
            let sampled = (0..SECTOR_COLUMNS).step_by(211).flat_map(|i| {
                let rows = (0..SECTOR_EDGE).step_by(7).chain([255]);
                rows.map(move |row| voxel(column, y, [i % SECTOR_EDGE, row, i / SECTOR_EDGE]))
            });
            let edited = (edits.iter()).flat_map(|[x, y, z]| {
                [y - 1, *y, y + 1].map(|y| VoxelCoordinate { x: *x, y, z: *z })
            });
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
        let terrain = world.terrain();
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

    /// A node with the slab that the table holds for a tree.
    fn table_node(words: &[u64]) -> [u64; NODE_WORDS] {
        let slab = root_slab(words);
        let [air, solid] = [slab >> 32, slab >> 48]
            .map(|bound| u64::from((f32::from(bound as i16) / TABLE_SLAB_SCALE).to_bits()));
        [0, 0, slab << 32, air | solid << 32]
    }

    /// Checks what the slabs of a column's sectors promise, and returns the share of points
    /// near their nodes that they promise something about.
    fn promised_share(world: &World, column: SectorColumn, heights: Range<i64>) -> f64 {
        let (mut promised, mut checked) = (0, 0);
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(world, column, heights.clone()));
        for y in heights {
            let SectorContent::Tree(words) = sectors.build(y) else {
                continue;
            };
            let table = table_node(words);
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
                        if scale == 6
                            && let Some(promise) = slab_says(&table, point)
                        {
                            assert_eq!(promise, is_solid, "{} in the table", place());
                            assert_eq!(slab_says(words, point), Some(is_solid));
                        }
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
        let ground = generated.terrain().height(3 * 256 + 100, -2 * 256 + 30) as i64;
        let voxel = VoxelCoordinate {
            x: 3 * 256 + 100,
            y: ground + 9,
            z: -2 * 256 + 30,
        };
        let mut edited = World::default();
        edited.set_voxel(voxel, Voxel::Solid);
        for level in [0, 1, 6, 11] {
            let column = SectorColumn { level, x: 3, z: -2 };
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
        let terrain = world.terrain();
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
                    let plane =
                        Plane::unpacked(stored_plane(words, voxel).expect("a visible leaf"));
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
        let height = i64::from(world.terrain().height(20, 40) as i32);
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
    fn edits_far_above_the_ground_bring_no_ground_with_them() {
        let mut world = World::default();
        // On level 1, 2^32 rows above the ground.
        let y = (1 << 33) + world.terrain().height(20, 40) as i64;
        world.set_voxel(VoxelCoordinate { x: 20, y, z: 40 }, Voxel::Solid);
        let column = SectorColumn {
            level: 1,
            x: 0,
            z: 0,
        };
        let y = (y >> 1).div_euclid(256);
        let mut builder = SectorBuilder::default();
        let mut sectors = builder.begin(ColumnSource::capture(&world, column, y..y + 1));
        // The edit covers an eighth of a coarse voxel, which stays air.
        assert_eq!(sectors.build(y), SectorContent::Air);
    }

    #[test]
    fn vertical_extents_match_a_scan() {
        let mut world = World::default();
        for (x, y, z) in [(3, 70, 9), (200, 71, 100), (31, 201, 77), (32, 200, 78)] {
            let y = SKY + y;
            world.set_voxel(VoxelCoordinate { x, y, z }, Voxel::Solid);
        }
        let column = SectorColumn {
            level: 0,
            x: 0,
            z: 0,
        };
        let mut builder = SectorBuilder::default();
        let y = SKY / 256;
        let mut sectors = builder.begin(ColumnSource::capture(&world, column, y..y + 1));
        let SectorContent::Tree(words) = sectors.build(y) else {
            panic!("the sector has four voxels");
        };
        assert_eq!(vertical_extent(words), [70, 202]);
    }

    #[test]
    fn edits_reach_coarser_levels() {
        let mut world = World::default();
        for i in 0..32 * 32 * 32 {
            let (x, y, z) = (i % 32 - 32, SKY + i / 32 % 32, i / 1024);
            world.set_voxel(VoxelCoordinate { x, y, z }, Voxel::Solid);
        }
        let mut builder = SectorBuilder::default();
        for level in 0..=5 {
            let edge = 32usize >> level;
            let column = SectorColumn { level, x: -1, z: 0 };
            let y = (SKY / 256) >> level;
            let mut sectors = builder.begin(ColumnSource::capture(&world, column, y..y + 1));
            let content = sectors.build(y);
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
        let y = SKY / 256;
        let mut sectors = builder.begin(ColumnSource::capture(&world, column, y..y + 1));
        assert_eq!(sectors.build(y), SectorContent::Air);
    }
}
