use jord::{terrain::constants::DEFAULT_WORLD_SEED, world::*};
#[test]
fn sparse_world_and_signed_addresses() {
    assert_eq!(CHUNK_EDGE_VOXELS, 64);
    assert_eq!(CHUNK_VOXEL_COUNT, 64 * 64 * 64);
    assert_eq!(REGION_EDGE_CHUNKS, 8);
    let world = World::default();
    assert_eq!(world.terrain_generation(), TerrainGeneration::Procedural);
    assert_eq!((world.region_count(), world.chunk_count()), (0, 0));
    for p in [
        ChunkPosition { x: 1, y: 0, z: 0 },
        ChunkPosition { x: 0, y: 0, z: 0 },
        ChunkPosition { x: 0, y: 0, z: 1 },
    ] {
        assert!(world.chunk_at(p).is_none());
    }
    let a = World::address_of(ChunkPosition {
        x: -1,
        y: -8,
        z: -9,
    });
    assert_eq!(
        a.region,
        RegionPosition {
            x: -1,
            y: -1,
            z: -2
        }
    );
    assert_eq!(a.local, LocalChunkPosition { x: 7, y: 0, z: 7 });
    let a = World::address_of(ChunkPosition {
        x: 4_000_000_000,
        y: -4_000_000_000,
        z: 4_000_000_007,
    });
    assert_eq!(
        a.region,
        RegionPosition {
            x: 500_000_000,
            y: -500_000_000,
            z: 500_000_000
        }
    );
    let mut edited = World::new(TerrainGeneration::Empty, DEFAULT_WORLD_SEED);
    let p = VoxelCoordinate {
        x: 1 << 50,
        y: -(1 << 49),
        z: (1 << 48) + 3,
    };
    assert!(edited.set_voxel(p, Voxel::Solid));
    assert_eq!(edited.voxel_at(p), Voxel::Solid);
    assert!(!edited.set_voxel(p, Voxel::Solid));
}
#[test]
fn chunks_preserve_exact_voxels() {
    let mut chunk = Chunk::new(Voxel::Solid);
    assert!(chunk.filled());
    assert_eq!(chunk.voxels().len(), CHUNK_VOXEL_COUNT);
    let p = VoxelPosition { x: 63, y: 0, z: 32 };
    chunk.set(p, Voxel::Air);
    assert_eq!(chunk.at(p), Voxel::Air);
    assert!(!chunk.filled());
}
