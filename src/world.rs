//! The authoritative world: procedural terrain plus sparse voxel edits.

use crate::{
    bits::low_bits,
    globe::{Face, Globe},
    terrain::{BLOCK_EDGE, Block, Terrain, solid_top, solid_tops},
    vector::{Vector, length, unit},
};
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

/// Edge of a full-size voxel in metres.
pub const VOXEL_EDGE: f64 = 1.0 / 16.0;
/// Earth's mean radius in metres, for tests.
#[cfg(test)]
pub const EARTH_RADIUS: f64 = 6_371_000.0;
/// A direction from a planet's centre for tests: on the line from pole to pole through the middle of a
/// face, where the grid runs from south to north.
#[cfg(test)]
pub const START: Vector = [0.0, 0.342_020_143_325_668_7, 0.939_692_620_785_908_4];
/// Edge of a logical chunk in voxels.
pub const CHUNK_EDGE: usize = 64;
/// Edge of a sector in voxels of its level.
pub const SECTOR_EDGE: usize = 256;
const CHUNK_COLUMNS: usize = CHUNK_EDGE * CHUNK_EDGE;
/// Coarsest level at which one chunk still covers a whole voxel.
pub const MAXIMUM_EDIT_LEVEL: u32 = CHUNK_EDGE.trailing_zeros();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Voxel {
    #[default]
    Air,
    Solid,
}

/// A full-size voxel: its column counted from the lowest corner of a face, and its height above
/// sea level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VoxelCoordinate {
    pub face: Face,
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
impl VoxelCoordinate {
    pub fn chunk(self) -> ChunkPosition {
        let edge = CHUNK_EDGE as i64;
        ChunkPosition {
            face: self.face,
            x: self.x.div_euclid(edge),
            y: self.y.div_euclid(edge),
            z: self.z.div_euclid(edge),
        }
    }
}
/// Ordered by face, then by the bits of x and z in turns, and then by y. Every square of 2^n by
/// 2^n columns of chunks that lies at a multiple of its edge is therefore contiguous.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkPosition {
    pub face: Face,
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
impl ChunkPosition {
    pub fn lowest_voxel(self) -> VoxelCoordinate {
        let [x, y, z] = [self.x, self.y, self.z].map(|axis| axis * CHUNK_EDGE as i64);
        VoxelCoordinate {
            face: self.face,
            x,
            y,
            z,
        }
    }
}
impl Ord for ChunkPosition {
    fn cmp(&self, other: &Self) -> Ordering {
        // The axis with the highest bit that differs decides.
        let [x, z] = [self.x ^ other.x, self.z ^ other.z].map(i64::leading_zeros);
        let columns = if x <= z {
            self.x.cmp(&other.x)
        } else {
            self.z.cmp(&other.z)
        };
        let faces = self.face.cmp(&other.face);
        faces.then(columns).then(self.y.cmp(&other.y))
    }
}
impl PartialOrd for ChunkPosition {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Occupancy of 64x64x64 voxels: one word per column, `z * 64 + x`, bits along y.
pub type DenseChunk = [u64; CHUNK_COLUMNS];

#[derive(Clone)]
struct EditedChunk {
    /// Final occupancy, terrain included.
    occupancy: Box<DenseChunk>,
    /// Voxels whose occupancy differs from the generated terrain.
    changed: Box<DenseChunk>,
    coarse: OnceLock<CoarseChunk>,
}

/// Majority-reduced copies of an edited chunk for voxel levels 1 to 6.
#[derive(Clone)]
struct CoarseChunk {
    levels: [Vec<u64>; MAXIMUM_EDIT_LEVEL as usize],
}
impl CoarseChunk {
    /// O(CHUNK_EDGE^3).
    fn reduce(occupancy: &DenseChunk) -> Self {
        let mut source = occupancy.to_vec();
        let mut edge = CHUNK_EDGE;
        let levels = std::array::from_fn(|_| {
            let half = edge / 2;
            let mut reduced = vec![0u64; half * half];
            for (i, column) in reduced.iter_mut().enumerate() {
                let (x, z) = (i % half * 2, i / half * 2);
                let corners = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .map(|(dx, dz)| source[(z + dz) * edge + x + dx]);
                for y in 0..half {
                    let solid: u32 = corners
                        .iter()
                        .map(|corner| (corner >> (2 * y) & 3).count_ones())
                        .sum();
                    *column |= u64::from(solid >= 4) << y;
                }
            }
            source.clone_from(&reduced);
            edge = half;
            reduced
        });
        Self { levels }
    }
}

/// A cheap, immutable view of an edited chunk that worker threads can hold.
#[derive(Clone)]
pub struct EditSnapshot(Arc<EditedChunk>);
impl EditSnapshot {
    /// Columns of the chunk in voxels of `level`, up to [`MAXIMUM_EDIT_LEVEL`]:
    /// `z * edge + x`, bits along y. O(1), but O(CHUNK_EDGE^3) for the first coarse
    /// level asked for.
    pub fn columns(&self, level: u32) -> &[u64] {
        let chunk = &*self.0;
        match level {
            0 => &*chunk.occupancy,
            _ => {
                let coarse = (chunk.coarse).get_or_init(|| CoarseChunk::reduce(&chunk.occupancy));
                &coarse.levels[level as usize - 1]
            }
        }
    }
}

/// A height above all ground, at the lower border of a sector on every level with edits.
#[cfg(test)]
pub const SKY: i64 = 16_384;

pub struct World {
    terrain: Terrain,
    edits: BTreeMap<ChunkPosition, EditSnapshot>,
    /// Voxels above sea level to the top of the highest voxel ever placed.
    highest_edit: i64,
    /// The same to the bottom of the lowest one ever changed.
    lowest_edit: i64,
}
#[cfg(test)]
impl Default for World {
    /// Some planet as large as Earth.
    fn default() -> Self {
        Self::new(Terrain::new(crate::terrain::DEFAULT_SEED, EARTH_RADIUS))
    }
}
impl World {
    pub fn new(terrain: Terrain) -> Self {
        Self {
            terrain,
            edits: BTreeMap::new(),
            highest_edit: i64::MIN,
            lowest_edit: i64::MAX,
        }
    }
    pub fn globe(&self) -> Globe {
        self.terrain.globe()
    }
    pub fn terrain(&self) -> Terrain {
        self.terrain
    }
    /// Between these heights, in voxels, lies everything that can be seen from afar: the ground
    /// before any edit, and what has been built on it.
    pub fn range(&self) -> [f64; 2] {
        let [lowest, highest] = self.terrain.range();
        [lowest, highest.max(self.highest_edit as f64)]
    }
    /// Below these heights, in voxels, all is solid, and above them, there is only air.
    pub fn bounds(&self) -> [f64; 2] {
        let [lowest, highest] = self.range();
        [lowest.min(self.lowest_edit as f64), highest]
    }
    /// The voxel at a position in metres from the planet's centre, which must not be that.
    pub fn voxel_around(&self, position: Vector) -> VoxelCoordinate {
        let (face, [x, z]) = self.globe().column(unit(position));
        let y = self.globe().height(length(position)).floor() as i64;
        VoxelCoordinate { face, x, y, z }
    }
    /// The voxel before any edit. O(BLOCK_EDGE).
    pub fn generated_voxel_at(&self, p: VoxelCoordinate) -> Voxel {
        if p.y < i64::from(solid_top(self.terrain.height(p.face, [p.x, p.z]), 0)) {
            Voxel::Solid
        } else {
            Voxel::Air
        }
    }
    /// O(log edited chunks), and the cost of [`Self::generated_voxel_at`] outside of them.
    pub fn voxel_at(&self, p: VoxelCoordinate) -> Voxel {
        match self.edits.get(&p.chunk()) {
            Some(edits) => {
                let (column, bit) = local(p);
                if edits.columns(0)[column] >> bit & 1 == 1 {
                    Voxel::Solid
                } else {
                    Voxel::Air
                }
            }
            None => self.generated_voxel_at(p),
        }
    }
    /// Number of voxels that differ from the generated terrain.
    #[cfg(test)]
    fn edit_count(&self) -> usize {
        self.edits
            .values()
            .flat_map(|chunk| chunk.0.changed.iter())
            .map(|column| column.count_ones() as usize)
            .sum()
    }
    /// Returns whether the voxel changed. O(log edited chunks + BLOCK_EDGE^2).
    pub fn set_voxel(&mut self, p: VoxelCoordinate, value: Voxel) -> bool {
        if self.voxel_at(p) == value {
            return false;
        }
        if value == Voxel::Solid {
            self.highest_edit = self.highest_edit.max(p.y + 1);
        }
        self.lowest_edit = self.lowest_edit.min(p.y);
        let position = p.chunk();
        let terrain = self.terrain;
        let snapshot = self.edits.entry(position).or_insert_with(|| {
            EditSnapshot(Arc::new(EditedChunk {
                occupancy: generate_chunk(terrain, position),
                changed: Box::new([0; CHUNK_COLUMNS]),
                coarse: OnceLock::new(),
            }))
        });
        // Copies the chunk if a worker still reads the previous version.
        let chunk = Arc::make_mut(&mut snapshot.0);
        let (column, bit) = local(p);
        chunk.occupancy[column] ^= 1 << bit;
        chunk.changed[column] ^= 1 << bit;
        chunk.coarse = OnceLock::new();
        if chunk.changed.iter().all(|column| *column == 0) {
            self.edits.remove(&position);
        }
        true
    }
    pub fn all_edited_chunks(&self) -> impl Iterator<Item = (ChunkPosition, &EditSnapshot)> {
        self.edits.iter().map(|(p, chunk)| (*p, chunk))
    }
    pub fn is_edited(&self) -> bool {
        !self.edits.is_empty()
    }
    /// Edited chunks in a square of 2^`shift` chunks along x and z on a face, whose position counts
    /// such squares. O(log edited chunks + edited chunks in the square).
    pub fn edited_chunks(
        &self,
        face: Face,
        square: [i64; 2],
        shift: u32,
    ) -> impl Iterator<Item = (ChunkPosition, &EditSnapshot)> {
        let [x, z] = square.map(|axis| axis << shift);
        let last = (1 << shift) - 1;
        let first = ChunkPosition {
            face,
            x,
            y: i64::MIN,
            z,
        };
        let last = ChunkPosition {
            face,
            x: x + last,
            y: i64::MAX,
            z: z + last,
        };
        (self.edits.range(first..=last)).map(|(p, chunk)| (*p, chunk))
    }
}

/// Column index and bit of a voxel inside its chunk.
fn local(p: VoxelCoordinate) -> (usize, u32) {
    let edge = CHUNK_EDGE as i64;
    let (x, z) = (p.x.rem_euclid(edge), p.z.rem_euclid(edge));
    ((z * edge + x) as usize, p.y.rem_euclid(edge) as u32)
}

/// Generated occupancy of one chunk. O(BLOCK_EDGE^2).
fn generate_chunk(terrain: Terrain, position: ChunkPosition) -> Box<DenseChunk> {
    let chunks = (BLOCK_EDGE / CHUNK_EDGE) as i64;
    let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
    let mut tops = vec![0; BLOCK_EDGE * BLOCK_EDGE];
    let block = Block {
        face: position.face,
        level: 0,
        position: [position.x, position.z].map(|axis| axis.div_euclid(chunks)),
    };
    terrain.heights(block, &mut heights);
    solid_tops(&heights, 0, &mut tops);
    let [x, z] = [position.x, position.z].map(|axis| axis.rem_euclid(chunks) as usize * CHUNK_EDGE);
    let mut occupancy = Box::new([0; CHUNK_COLUMNS]);
    for (row, columns) in occupancy
        .as_chunks_mut::<CHUNK_EDGE>()
        .0
        .iter_mut()
        .enumerate()
    {
        let tops = &tops[(z + row) * BLOCK_EDGE + x..];
        for (column, top) in columns.iter_mut().zip(tops) {
            let bottom = position.y * CHUNK_EDGE as i64;
            *column = low_bits((i64::from(*top) - bottom).clamp(0, 64) as u32);
        }
    }
    occupancy
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face() -> Face {
        Face::of([0.0, -1.0, 0.2])
    }
    fn at(x: i64, y: i64, z: i64) -> VoxelCoordinate {
        VoxelCoordinate {
            face: face(),
            x,
            y,
            z,
        }
    }
    /// The edited chunk whose lowest voxel is at x 0, y [`SKY`], z 0.
    fn snapshot_at_sky(world: &World) -> EditSnapshot {
        let y = at(0, SKY, 0).chunk().y;
        let mut chunks = world.edited_chunks(face(), [0, 0], 0);
        chunks.find(|(p, _)| p.y == y).unwrap().1.clone()
    }

    #[test]
    fn edits_override_terrain_and_disappear_when_reverted() {
        let mut world = World::default();
        let height = i64::from(solid_top(world.terrain().height(face(), [65_000, 130]), 0));
        let ground = at(65_000, height - 1, 130);
        assert_eq!(world.voxel_at(ground), Voxel::Solid);
        assert_eq!(world.voxel_at(at(65_000, height, 130)), Voxel::Air);
        assert!(!world.set_voxel(ground, Voxel::Solid));
        assert!(world.set_voxel(ground, Voxel::Air));
        assert_eq!(world.voxel_at(ground), Voxel::Air);
        assert_eq!(world.voxel_at(at(65_000, height - 2, 130)), Voxel::Solid);
        assert_eq!(world.generated_voxel_at(ground), Voxel::Solid);
        assert_eq!(world.edit_count(), 1);
        assert!(world.set_voxel(ground, Voxel::Solid));
        assert_eq!(world.edit_count(), 0);
        assert!(world.edits.is_empty());
    }

    #[test]
    fn what_is_built_above_the_highest_peaks_counts_as_in_sight() {
        let mut world = World::default();
        let ground = world.range();
        world.set_voxel(at(0, 3, 0), Voxel::Solid);
        assert_eq!(world.range(), ground);
        world.set_voxel(at(0, SKY, 0), Voxel::Solid);
        assert_eq!(world.range(), [ground[0], (SKY + 1) as f64]);
    }

    #[test]
    fn a_held_snapshot_does_not_see_later_edits() {
        let mut world = World::default();
        world.set_voxel(at(1, SKY + 2, 3), Voxel::Solid);
        let snapshot = snapshot_at_sky(&world);
        world.set_voxel(at(1, SKY + 5, 3), Voxel::Solid);
        assert_eq!(snapshot.columns(0)[3 * 64 + 1], 1 << 2);
        assert_eq!(world.voxel_at(at(1, SKY + 5, 3)), Voxel::Solid);
    }

    #[test]
    fn coarse_chunks_keep_the_majority() {
        let mut world = World::default();
        for x in 0..8 {
            for z in 0..8 {
                for y in SKY..SKY + 5 {
                    world.set_voxel(at(x, y, z), Voxel::Solid);
                }
            }
        }
        let snapshot = snapshot_at_sky(&world);
        // Five solid layers: two and a half coarse voxels, rounded up on ties.
        assert_eq!(snapshot.columns(1)[0], 0b111);
        assert_eq!(snapshot.columns(1)[4], 0);
        assert_eq!(snapshot.columns(2)[0], 0b11);
        assert_eq!(snapshot.columns(3)[0], 0b1);
        assert_eq!(snapshot.columns(6), [0]);
    }

    #[test]
    fn edited_chunks_are_found_in_squares_of_every_size() {
        let mut world = World::default();
        let sky = at(0, SKY, 0).chunk().y;
        let chunks: Vec<_> = (0..200)
            .map(|i| ChunkPosition {
                face: face(),
                x: i * 37 % 41,
                y: sky + i % 3,
                z: i * 53 % 43,
            })
            .collect();
        for p in &chunks {
            world.set_voxel(at(p.x * 64, p.y * 64, p.z * 64), Voxel::Solid);
        }
        for shift in 0..6 {
            let square = |p: &ChunkPosition| [p.x >> shift, p.z >> shift];
            for of in &chunks {
                let mut expected: Vec<_> = (chunks.iter().copied())
                    .filter(|p| square(p) == square(of))
                    .collect();
                expected.sort();
                let found = world.edited_chunks(face(), square(of), shift);
                assert_eq!(found.map(|(p, _)| p).collect::<Vec<_>>(), expected);
            }
        }
    }
}
