//! The authoritative world: procedural terrain plus sparse voxel edits.

use crate::{
    bits::low_bits,
    terrain::{ColumnGrid, DEFAULT_SEED, Terrain, solid_top, solid_tops},
};
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    ops::Range,
    sync::{Arc, OnceLock},
};

/// Edge of a full-size voxel in metres.
pub const VOXEL_EDGE: f64 = 1.0 / 16.0;
/// Earth's mean radius in metres.
pub const PLANET_RADIUS: f64 = 6_371_000.0;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VoxelCoordinate {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
impl VoxelCoordinate {
    pub fn chunk(self) -> ChunkPosition {
        let edge = CHUNK_EDGE as i64;
        ChunkPosition {
            x: self.x.div_euclid(edge),
            y: self.y.div_euclid(edge),
            z: self.z.div_euclid(edge),
        }
    }
}
/// Ordered by the bits of x and z in turns, and then by y. Every square of 2^n by 2^n columns
/// of chunks that lies at a multiple of its edge is therefore contiguous.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkPosition {
    pub x: i64,
    pub y: i64,
    pub z: i64,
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
        columns.then(self.y.cmp(&other.y))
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
}
impl Default for World {
    fn default() -> Self {
        Self {
            terrain: Terrain { seed: DEFAULT_SEED },
            edits: BTreeMap::new(),
        }
    }
}
impl World {
    pub fn terrain(&self) -> Terrain {
        self.terrain
    }
    /// The voxel before any edit. O(1).
    pub fn generated_voxel_at(&self, p: VoxelCoordinate) -> Voxel {
        if p.y < i64::from(solid_top(self.terrain.height(p.x, p.z), 0)) {
            Voxel::Solid
        } else {
            Voxel::Air
        }
    }
    /// O(log edited chunks).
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
    /// Returns whether the voxel changed. O(log edited chunks + CHUNK_EDGE^2).
    pub fn set_voxel(&mut self, p: VoxelCoordinate, value: Voxel) -> bool {
        if self.voxel_at(p) == value {
            return false;
        }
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
    /// Edited chunks at heights `y` in a square of 2^`shift` chunks along x and z, whose
    /// position counts such squares.
    /// O(log edited chunks + edited chunks in the square, whatever their y).
    pub fn edited_chunks(
        &self,
        square: [i64; 2],
        shift: u32,
        y: Range<i64>,
    ) -> impl Iterator<Item = (ChunkPosition, &EditSnapshot)> {
        let [x, z] = square.map(|axis| axis << shift);
        let last = (1 << shift) - 1;
        let first = ChunkPosition { x, y: i64::MIN, z };
        let last = ChunkPosition {
            x: x + last,
            y: i64::MAX,
            z: z + last,
        };
        (self.edits.range(first..=last))
            .filter(move |(p, _)| y.contains(&p.y))
            .map(|(p, chunk)| (*p, chunk))
    }
}

/// Column index and bit of a voxel inside its chunk.
fn local(p: VoxelCoordinate) -> (usize, u32) {
    let edge = CHUNK_EDGE as i64;
    let (x, z) = (p.x.rem_euclid(edge), p.z.rem_euclid(edge));
    ((z * edge + x) as usize, p.y.rem_euclid(edge) as u32)
}

/// Generated occupancy of one chunk. O(CHUNK_EDGE^2).
fn generate_chunk(terrain: Terrain, position: ChunkPosition) -> Box<DenseChunk> {
    let mut occupancy = Box::new([0; CHUNK_COLUMNS]);
    let edge = CHUNK_EDGE as i64;
    let mut heights = [0.0; CHUNK_COLUMNS];
    let mut tops = [0; CHUNK_COLUMNS];
    let grid = ColumnGrid {
        origin: [position.x * edge, position.z * edge],
        stride_shift: 0,
        size: CHUNK_EDGE,
    };
    terrain.heights(grid, &mut heights);
    solid_tops(&heights, 0, &mut tops);
    for (column, top) in occupancy.iter_mut().zip(tops) {
        *column = low_bits((i64::from(top) - position.y * edge).clamp(0, 64) as u32);
    }
    occupancy
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i64, y: i64, z: i64) -> VoxelCoordinate {
        VoxelCoordinate { x, y, z }
    }
    /// The edited chunk whose lowest voxel is at x 0, y [`SKY`], z 0.
    fn snapshot_at_sky(world: &World) -> EditSnapshot {
        let y = at(0, SKY, 0).chunk().y;
        let mut chunks = world.edited_chunks([0, 0], 0, y..y + 1);
        chunks.next().unwrap().1.clone()
    }

    #[test]
    fn edits_override_terrain_and_disappear_when_reverted() {
        let mut world = World::default();
        let height = i64::from(solid_top(world.terrain().height(-65, 130), 0));
        let ground = at(-65, height - 1, 130);
        assert_eq!(world.voxel_at(ground), Voxel::Solid);
        assert_eq!(world.voxel_at(at(-65, height, 130)), Voxel::Air);
        assert!(!world.set_voxel(ground, Voxel::Solid));
        assert!(world.set_voxel(ground, Voxel::Air));
        assert_eq!(world.voxel_at(ground), Voxel::Air);
        assert_eq!(world.voxel_at(at(-65, height - 2, 130)), Voxel::Solid);
        assert_eq!(world.generated_voxel_at(ground), Voxel::Solid);
        assert_eq!(world.edit_count(), 1);
        assert!(world.set_voxel(ground, Voxel::Solid));
        assert_eq!(world.edit_count(), 0);
        assert!(world.edits.is_empty());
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
                x: i * 37 % 41 - 20,
                y: sky + i % 3,
                z: i * 53 % 43 - 20,
            })
            .collect();
        for p in &chunks {
            world.set_voxel(at(p.x * 64, p.y * 64, p.z * 64), Voxel::Solid);
        }
        for shift in 0..6 {
            let square = |p: &ChunkPosition| [p.x >> shift, p.z >> shift];
            for of in &chunks {
                let mut expected: Vec<_> = (chunks.iter().copied())
                    .filter(|p| square(p) == square(of) && p.y > sky)
                    .collect();
                expected.sort();
                let found = world.edited_chunks(square(of), shift, sky + 1..sky + 9);
                assert_eq!(found.map(|(p, _)| p).collect::<Vec<_>>(), expected);
            }
        }
    }
}
