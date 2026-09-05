use jord::{terrain::constants::*, terrain::*, world::*};
fn height(x: i64, z: i64) -> f32 {
    terrain_height_voxels(split_coordinate(x), split_coordinate(z), DEFAULT_WORLD_SEED)
}
#[test]
fn terrain_features_are_sixteen_times_larger_without_resizing_voxels() {
    assert_eq!(jord::world_coordinates::VOXEL_EDGE_LENGTH, 1.0 / 16.0);
    assert_eq!(
        [
            WAVELENGTH_2048M_SHIFT,
            WAVELENGTH_1024M_SHIFT,
            WAVELENGTH_512M_SHIFT,
            WAVELENGTH_128M_SHIFT
        ]
        .map(|s| (1u32 << s) / 16),
        [2048, 1024, 512, 128]
    );
    assert_eq!(
        [
            WARP_AMPLITUDE_VOXELS,
            BASE_HEIGHT_VOXELS,
            BROAD_AMPLITUDE_VOXELS,
            RIDGE_AMPLITUDE_VOXELS,
            DETAIL_AMPLITUDE_VOXELS
        ],
        [4096.0, 1024.0, 4608.0, 2560.0, 320.0]
    );
    assert_eq!(
        [MINIMUM_HEIGHT_VOXELS, MAXIMUM_HEIGHT_VOXELS],
        [-3904.0, 8512.0]
    );
    // The former seed fixture at (12345.5, -67889.5), enlarged 16x.
    // Its new location falls between voxel centres; allow that half-voxel offset.
    let former = f32::from_bits(0x42c93a6b);
    assert!((height(12345 * 16 + 7, -67890 * 16 + 7) / 16.0 - former).abs() < 0.1);
}
#[test]
fn canonical_seed_and_sparse_overrides() {
    let mut world = World::default();
    let solid = VoxelCoordinate {
        x: 0,
        y: MINIMUM_HEIGHT_VOXELS as i64 - 512,
        z: 0,
    };
    let air = VoxelCoordinate {
        x: 0,
        y: MAXIMUM_HEIGHT_VOXELS as i64 + 1024,
        z: 0,
    };
    assert_eq!(world.generated_voxel_at(solid), Voxel::Solid);
    assert_eq!(world.generated_voxel_at(air), Voxel::Air);
    let empty = World::new(TerrainGeneration::Empty, DEFAULT_WORLD_SEED);
    assert_eq!(empty.generated_voxel_at(solid), Voxel::Air);
    assert_eq!(empty.generated_voxel_at(air), Voxel::Air);
    for (p, v) in [(solid, Voxel::Air), (air, Voxel::Solid)] {
        assert!(world.set_voxel(p, v));
        assert_eq!(world.voxel_at(p), v);
        assert!(!world.set_voxel(p, v));
    }
    assert_eq!(height(12345, -67890).to_bits(), 0x45173c69);
    assert_eq!(
        world.generated_voxel_at(VoxelCoordinate {
            x: 265 * 16 + 7,
            y: 48 * 16 + 8,
            z: -38 * 16 + 7
        }),
        Voxel::Air
    );
    let values = [
        height(-3001, -2759),
        height(137, 911),
        height(2803, -419),
        height(733, 3621),
    ];
    assert!(
        values.iter().copied().reduce(f32::max).unwrap()
            - values.iter().copied().reduce(f32::min).unwrap()
            > 32.0
    );
}
#[test]
fn split_coordinates_preserve_borders_and_high_words() {
    for (a, b, z) in [((1i64 << 40) - 16, 1i64 << 40, 31), (-32, -16, -17)] {
        let left = add_split_coordinate(split_coordinate(a), 16);
        let right = split_coordinate(b);
        assert_eq!(left, right);
        assert_eq!(
            terrain_height_voxels(left, split_coordinate(z), DEFAULT_WORLD_SEED),
            terrain_height_voxels(right, split_coordinate(z), DEFAULT_WORLD_SEED)
        );
    }
    for value in [0, -1, i64::MIN, i64::MAX, 1 << 54] {
        assert_eq!(join_split_coordinate(split_coordinate(value)), value);
    }
    for (value, expected) in [(-1, -1), (-32768, -1), (-32769, -2)] {
        assert_eq!(
            join_split_coordinate(floor_shift_split_coordinate(
                split_coordinate(value),
                WAVELENGTH_2048M_SHIFT
            )),
            expected
        );
    }
    let far = 1i64 << 42;
    assert_eq!(height(far, -far), height(far, -far));
    assert_ne!(height(far, -far), height(far + 257, -far));
    assert_ne!(height(far, -far), height(far + (1 << 32), -far));
}
#[test]
fn terrain_envelope_and_float_height_error() {
    assert!(terrain_lod_surface_uncertainty_metres(15) > terrain_lod_omitted_error_metres(15));
    assert_eq!(
        terrain_lod_surface_uncertainty_metres(16),
        terrain_lod_omitted_error_metres(16)
    );
    for z in (-16384..=16384).step_by(509) {
        for x in (-16384..=16384).step_by(521) {
            assert!((MINIMUM_HEIGHT_VOXELS..=MAXIMUM_HEIGHT_VOXELS).contains(&height(x, z)));
        }
    }
}
