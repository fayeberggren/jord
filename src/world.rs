//! The authoritative world: procedural terrain plus sparse voxel edits.

use crate::terrain::{ColumnGrid, DEFAULT_SEED, Terrain, solid_top, solid_tops};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

/// Edge of a logical chunk in voxels.
pub const CHUNK_EDGE: usize = 64;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChunkPosition {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}

/// Occupancy of 64x64x64 voxels: one word per column, `z * 64 + x`, bits along y.
pub type DenseChunk = [u64; CHUNK_COLUMNS];

/// A word with the lowest `count` bits set, for any `count`.
#[inline(always)]
pub fn low_bits(count: i32) -> u64 {
    if count >= 64 {
        !0
    } else {
        (1u64 << count.max(0)).wrapping_sub(1)
    }
}

struct EditedChunk {
    /// Final occupancy, terrain included.
    occupancy: Box<DenseChunk>,
    /// Voxels whose occupancy differs from the generated terrain.
    changed: Box<DenseChunk>,
    coarse: OnceLock<CoarseChunk>,
}

/// Majority-reduced copies of an edited chunk for voxel levels 1 to 6.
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
    /// `z * edge + x`, bits along y. O(1) once the coarse copies exist.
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
        if Arc::get_mut(&mut snapshot.0).is_none() {
            // A worker still reads the previous version.
            *snapshot = EditSnapshot(Arc::new(EditedChunk {
                occupancy: snapshot.0.occupancy.clone(),
                changed: snapshot.0.changed.clone(),
                coarse: OnceLock::new(),
            }));
        }
        let chunk = Arc::get_mut(&mut snapshot.0).expect("the chunk was just made unique");
        let (column, bit) = local(p);
        chunk.occupancy[column] ^= 1 << bit;
        chunk.changed[column] ^= 1 << bit;
        chunk.coarse = OnceLock::new();
        if chunk.changed.iter().all(|column| *column == 0) {
            self.edits.remove(&position);
        }
        true
    }
    /// Edited chunks inside `minimum..maximum`, in chunk coordinates.
    /// O(log n + edited chunks sharing the x range).
    pub fn edited_chunks(
        &self,
        minimum: ChunkPosition,
        maximum: ChunkPosition,
    ) -> impl Iterator<Item = (ChunkPosition, &EditSnapshot)> {
        let first = ChunkPosition {
            x: minimum.x,
            y: i64::MIN,
            z: i64::MIN,
        };
        self.edits
            .range(first..)
            .take_while(move |(p, _)| p.x < maximum.x)
            .filter(move |(p, _)| {
                (minimum.y..maximum.y).contains(&p.y) && (minimum.z..maximum.z).contains(&p.z)
            })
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
        *column = low_bits((i64::from(top) - position.y * edge).clamp(0, 64) as i32);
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
        let start = at(0, SKY, 0).chunk();
        let end = at(64, SKY + 64, 64).chunk();
        world.edited_chunks(start, end).next().unwrap().1.clone()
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
    fn edited_chunk_queries_respect_all_axes() {
        let mut world = World::default();
        for (x, y, z) in [(0, 0, 0), (64, 0, 0), (0, -1, 0), (0, 0, 200)] {
            world.set_voxel(at(x, SKY + y, z), Voxel::Solid);
        }
        let start = at(0, SKY, 0).chunk();
        let y = start.y + 1;
        let count = |x, z| {
            world
                .edited_chunks(start, ChunkPosition { x, y, z })
                .count()
        };
        assert_eq!(count(1, 1), 1);
        assert_eq!(count(2, 1), 2);
        assert_eq!(count(2, 4), 3);
    }
}
