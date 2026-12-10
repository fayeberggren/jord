use crate::terrain::{constants::DEFAULT_WORLD_SEED, split_coordinate, terrain_height_voxels};
use std::collections::BTreeMap;

pub const CHUNK_EDGE_VOXELS: i64 = 64;
pub const REGION_EDGE_CHUNKS: i64 = 8;
pub const CHUNK_VOXEL_COUNT: usize = 64 * 64 * 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Voxel {
    #[default]
    Air,
    Solid,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerrainGeneration {
    Empty,
    #[default]
    Procedural,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VoxelCoordinate {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChunkPosition {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RegionPosition {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalChunkPosition {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}
#[derive(Clone, Copy, Debug)]
pub struct VoxelPosition {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}
pub struct ChunkAddress {
    pub region: RegionPosition,
    pub local: LocalChunkPosition,
}

pub struct Chunk {
    voxels: Box<[Voxel]>,
}
impl Chunk {
    pub fn new(fill: Voxel) -> Self {
        Self {
            voxels: vec![fill; CHUNK_VOXEL_COUNT].into_boxed_slice(),
        }
    }
    fn index(p: VoxelPosition) -> usize {
        assert!(
            (0..64).contains(&p.x) && (0..64).contains(&p.y) && (0..64).contains(&p.z),
            "Voxel position outside chunk"
        );
        (p.x + p.y * 64 + p.z * 4096) as usize
    }
    pub fn at(&self, p: VoxelPosition) -> Voxel {
        self.voxels[Self::index(p)]
    }
    pub fn set(&mut self, p: VoxelPosition, value: Voxel) {
        self.voxels[Self::index(p)] = value;
    }
    pub fn filled(&self) -> bool {
        self.voxels.iter().all(|v| *v == Voxel::Solid)
    }
    pub fn voxels(&self) -> &[Voxel] {
        &self.voxels
    }
}
#[derive(Default)]
pub struct Region {
    chunks: BTreeMap<LocalChunkPosition, Chunk>,
}
impl Region {
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }
}

pub struct World {
    generation: TerrainGeneration,
    seed: u32,
    revision: u64,
    regions: BTreeMap<RegionPosition, Region>,
    edits: BTreeMap<VoxelCoordinate, Voxel>,
    changes: BTreeMap<VoxelCoordinate, u64>,
}
impl Default for World {
    fn default() -> Self {
        Self::new(TerrainGeneration::Procedural, DEFAULT_WORLD_SEED)
    }
}
impl World {
    pub fn new(generation: TerrainGeneration, seed: u32) -> Self {
        Self {
            generation,
            seed,
            revision: 1,
            regions: BTreeMap::new(),
            edits: BTreeMap::new(),
            changes: BTreeMap::new(),
        }
    }
    pub fn region_count(&self) -> usize {
        self.regions.len()
    }
    pub fn chunk_count(&self) -> usize {
        self.regions.values().map(Region::chunk_count).sum()
    }
    pub fn address_of(p: ChunkPosition) -> ChunkAddress {
        ChunkAddress {
            region: RegionPosition {
                x: p.x.div_euclid(8),
                y: p.y.div_euclid(8),
                z: p.z.div_euclid(8),
            },
            local: LocalChunkPosition {
                x: p.x.rem_euclid(8) as i32,
                y: p.y.rem_euclid(8) as i32,
                z: p.z.rem_euclid(8) as i32,
            },
        }
    }
    pub fn chunk_at(&self, p: ChunkPosition) -> Option<&Chunk> {
        let a = Self::address_of(p);
        self.regions.get(&a.region)?.chunks.get(&a.local)
    }
    pub fn generated_voxel_at(&self, p: VoxelCoordinate) -> Voxel {
        if self.generation == TerrainGeneration::Empty {
            return Voxel::Air;
        }
        let height = terrain_height_voxels(split_coordinate(p.x), split_coordinate(p.z), self.seed);
        if p.y <= (height - 0.5).floor() as i64 {
            Voxel::Solid
        } else {
            Voxel::Air
        }
    }
    pub fn voxel_at(&self, p: VoxelCoordinate) -> Voxel {
        self.edits
            .get(&p)
            .copied()
            .unwrap_or_else(|| self.generated_voxel_at(p))
    }
    pub fn terrain_generation(&self) -> TerrainGeneration {
        self.generation
    }
    pub fn world_seed(&self) -> u32 {
        self.seed
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn edits(&self) -> &BTreeMap<VoxelCoordinate, Voxel> {
        &self.edits
    }
    pub fn change_revisions(&self) -> &BTreeMap<VoxelCoordinate, u64> {
        &self.changes
    }
    pub fn set_voxel(&mut self, p: VoxelCoordinate, value: Voxel) -> bool {
        let existing_edit = self.edits.get(&p).copied();
        let generated = self.generated_voxel_at(p);
        let current = existing_edit.unwrap_or(generated);
        if current == value {
            return false;
        }
        self.revision = self
            .revision
            .checked_add(1)
            .expect("World revision exhausted");
        if value == generated {
            self.edits.remove(&p);
        } else {
            self.edits.insert(p, value);
        }
        self.changes.insert(p, self.revision);
        if !self.regions.is_empty() {
            let a = Self::address_of(ChunkPosition {
                x: p.x.div_euclid(64),
                y: p.y.div_euclid(64),
                z: p.z.div_euclid(64),
            });
            if let Some(chunk) = self
                .regions
                .get_mut(&a.region)
                .and_then(|r| r.chunks.get_mut(&a.local))
            {
                chunk.set(
                    VoxelPosition {
                        x: p.x.rem_euclid(64) as i32,
                        y: p.y.rem_euclid(64) as i32,
                        z: p.z.rem_euclid(64) as i32,
                    },
                    value,
                );
            }
        }
        true
    }
}
