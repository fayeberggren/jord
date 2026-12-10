use jord::{
    terrain::constants::{DEFAULT_WORLD_SEED, MAXIMUM_HEIGHT_VOXELS, MINIMUM_HEIGHT_VOXELS},
    voxel_hierarchy::*,
    world::*,
};
fn empty() -> World {
    World::new(TerrainGeneration::Empty, DEFAULT_WORLD_SEED)
}
fn key(lod: u32, x: i64, y: i64, z: i64) -> PageKey {
    PageKey { lod, x, y, z }
}
fn pos(x: i64, y: i64, z: i64) -> VoxelCoordinate {
    VoxelCoordinate { x, y, z }
}
fn index(x: usize, y: usize, z: usize) -> usize {
    x + y * 16 + z * 256
}
#[test]
fn exact_classification_and_adjacent_edits() {
    let mut world = World::default();
    let uniform = key(0, 0, MINIMUM_HEIGHT_VOXELS as i64 / 16 - 2, 0);
    let b = page_bounds(uniform);
    assert!(matches!(
        WorldGenerator::new(&world)
            .exact_node(key(0, 0, MAXIMUM_HEIGHT_VOXELS as i64 / 16 + 2, 0))
            .payload,
        HierarchyPayload::Empty
    ));
    assert!(matches!(
        WorldGenerator::new(&world).exact_node(uniform).payload,
        HierarchyPayload::Uniform(Voxel::Solid)
    ));
    let mut bordered = World::default();
    bordered.set_voxel(
        pos(b.minimum.x + 2, b.maximum.y, b.minimum.z + 3),
        Voxel::Air,
    );
    assert!(matches!(
        WorldGenerator::new(&bordered).exact_node(uniform).payload,
        HierarchyPayload::DenseLeaf(_)
    ));
    world.set_voxel(
        pos(b.minimum.x + 2, b.minimum.y + 14, b.minimum.z + 3),
        Voxel::Air,
    );
    let HierarchyPayload::DenseLeaf(dense) =
        WorldGenerator::new(&world).exact_node(uniform).payload
    else {
        panic!("Missing dense leaf");
    };
    assert_eq!(dense[index(2, 14, 3)], Voxel::Air);
    // A sparse edit makes this node mixed regardless of the terrain profile.
    world.set_voxel(pos(1, 1, 1), Voxel::Air);
    let HierarchyPayload::Mixed(children) = WorldGenerator::new(&world)
        .exact_node(key(1, 0, 0, 0))
        .payload
    else {
        panic!("Missing mixed children");
    };
    assert_eq!(children[0], key(0, 0, 0, 0));
    assert_eq!(children[7], key(0, 1, 1, 1));
}
#[test]
fn filtered_reduction_preserves_thin_surfaces() {
    assert_eq!(std::mem::size_of::<FilteredCell>(), 16);
    assert_eq!(RENDER_BRICK_CELL_COUNT, 4096);
    let mut children = [FilteredCell::default(); 8];
    children[7] = make_exact_uniform_cell(0b001011);
    let reduced = reduce_filtered_children(&children, 0.0625);
    assert_eq!(cell_occupancy(&reduced), 32);
    assert!(
        face_coverage(&reduced, VoxelFace::PositiveX) > 0
            && face_coverage(&reduced, VoxelFace::PositiveY) > 0
    );
    assert_eq!(face_coverage(&reduced, VoxelFace::NegativeZ), 0);
    assert!(cell_has_flag(
        &reduced,
        FilteredCellFlag::AppearanceVariation
    ));
    let mut children = [make_exact_empty_cell(); 8];
    children[0] = make_exact_uniform_cell(1 << VoxelFace::PositiveY as u8);
    assert!(
        face_coverage(
            &reduce_filtered_children(&children, 0.0625),
            VoxelFace::PositiveY
        ) > 0
    );
    let mut feature = make_exact_uniform_cell(63);
    for lod in 1..=8 {
        let mut children = [make_exact_empty_cell(); 8];
        children[0] = feature;
        feature = reduce_filtered_children(&children, cell_edge_voxels(lod - 1) as f32 / 16.0);
    }
    assert!(
        !cell_has_flag(&feature, FilteredCellFlag::ExactEmpty)
            && cell_has_flag(&feature, FilteredCellFlag::UnboundedVisualError)
    );
    assert_eq!(mip_dimensions(), [16, 8, 4, 2, 1]);
    assert_eq!(mip_sample_count(), 4681);
    assert_eq!(mip_sample_count() - 4096, 585);
}
#[test]
fn page_chunk_region_borders_and_revision_invalidation() {
    let mut world = empty();
    let mut builder = LodBuilder::new(&mut world);
    for (x, y, z, page) in [(15, 2, 2, 0), (63, 4, 4, 3), (511, 6, 6, 31)] {
        builder.edit(pos(x, y, z), Voxel::Solid);
        builder.edit(pos(x + 1, y, z), Voxel::Solid);
        assert_eq!(
            face_coverage(
                &builder.filtered_page(key(0, page, 0, 0)).cells[index(15, y as usize, z as usize)],
                VoxelFace::PositiveX
            ),
            0
        );
    }
    let first = builder.filtered_page(key(2, 0, 0, 0)).clone();
    builder.clear_cache();
    assert_eq!(first.cells, builder.filtered_page(key(2, 0, 0, 0)).cells);
    let invalid = builder.edit(pos(-1, 0, -17), Voxel::Solid);
    for p in [key(0, -1, 0, -2), key(1, -1, 0, -1), key(0, -1, -1, -2)] {
        assert!(invalid.pages.contains(&p));
    }
    let repeated = builder.edit(pos(-1, 0, -17), Voxel::Solid);
    assert!(repeated.pages.is_empty());
    assert_eq!(repeated.world_revision, invalid.world_revision);
    let old = builder.filtered_page(key(0, 0, 0, 0)).clone();
    builder.edit(pos(0, 0, 0), Voxel::Solid);
    let parent = builder.filtered_page(key(1, 0, 0, 0)).clone();
    assert!(!page_revisions_are_compatible(&parent, &old, 0));
    assert!(page_revisions_are_compatible(
        &parent,
        builder.filtered_page(key(0, 0, 0, 0)),
        0
    ));
    let mut world = empty();
    let mut builder = LodBuilder::new(&mut world);
    builder.edit(pos(15, 2, 2), Voxel::Solid);
    let exposed = builder.filtered_page(key(0, 0, 0, 0)).cells[index(15, 2, 2)];
    builder.edit(pos(16, 2, 2), Voxel::Solid);
    assert_eq!(face_coverage(&exposed, VoxelFace::PositiveX), 15);
    assert_eq!(
        face_coverage(
            &builder.filtered_page(key(0, 0, 0, 0)).cells[index(15, 2, 2)],
            VoxelFace::PositiveX
        ),
        0
    );
}
#[test]
fn logical_page_bounds_reject_overflow() {
    assert!(std::panic::catch_unwind(|| page_bounds(key(0, i64::MAX / 16, 0, 0))).is_err());
    assert!(std::panic::catch_unwind(|| child_page_keys(key(1, i64::MAX, 0, 0))).is_err());
}

#[test]
fn edit_invalidates_diagonal_and_corner_border_neighbors() {
    let mut world = empty();
    let mut builder = LodBuilder::new(&mut world);
    let _ = builder.filtered_page(key(0, 0, 0, 0));
    let invalid = builder.edit(pos(16, 16, 16), Voxel::Solid);
    assert!(
        invalid.pages.contains(&key(0, 0, 0, 0)),
        "Corner-adjacent edit must invalidate page (0,0,0,0)"
    );
    let cached_rev = builder.filtered_page(key(0, 0, 0, 0)).revision;
    let generator_rev = WorldGenerator::new(&world).revision_for(page_bounds(key(0, 0, 0, 0)));
    assert_eq!(cached_rev, generator_rev);
}
