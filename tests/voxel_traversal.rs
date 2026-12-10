use jord::{
    terrain::constants::DEFAULT_WORLD_SEED, voxel_hierarchy::*, voxel_traversal::*, world::*,
    world_coordinates::*,
};
fn empty() -> World {
    World::new(TerrainGeneration::Empty, DEFAULT_WORLD_SEED)
}
fn p(x: i64, y: i64, z: i64) -> VoxelCoordinate {
    VoxelCoordinate { x, y, z }
}
fn k(lod: u32, x: i64, y: i64, z: i64) -> PageKey {
    PageKey { lod, x, y, z }
}
fn normal(v: Vec3d) -> Vec3d {
    v * (1.0 / v.length())
}
fn from_local(f: TangentFrame, v: Vec3d) -> Vec3d {
    f.centre + f.x_axis * v.x + f.y_axis * v.y + f.z_axis * v.z
}
fn same(a: Option<FirstHit>, b: Option<FirstHit>) {
    match (a, b) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            assert_eq!(a.voxel, b.voxel);
            assert!((a.distance - b.distance).abs() < 1e-9);
            assert!((a.normal - b.normal).length() < 1e-9);
        }
        _ => panic!("Hit presence differs"),
    }
}
#[test]
fn hierarchy_matches_exact_brute_force_for_stress_scene() {
    let mut world = empty();
    for z in 0..48 {
        for x in 0..48 {
            if (x + z) & 1 == 0 {
                world.set_voxel(p(x, 0, z), Voxel::Solid);
            }
        }
    }
    for step in 0..24 {
        for y in 1..=step / 4 + 1 {
            world.set_voxel(p(step, y, step), Voxel::Solid);
        }
    }
    for y in 1..32 {
        world.set_voxel(p(8, y, 40), Voxel::Solid);
    }
    for x in 4..44 {
        world.set_voxel(p(x, 20, 12), Voxel::Solid);
    }
    for y in 2..18 {
        for z in 28..44 {
            if !(y > 6 && y < 14 && z > 32 && z < 40) {
                world.set_voxel(p(36, y, z), Voxel::Solid);
            }
        }
    }
    let coords = WorldCoordinateSystem::default();
    let anchor = HorizontalAnchor { x: 1.5, z: 1.5 };
    let roots = [k(2, 0, 0, 0)];
    let origin = Vec3d::new(0.0, 3.0, 0.0);
    let target = |x: f64, y: f64, z: f64| {
        normal(
            coords.map(
                anchor,
                Vec3d::new((x + 0.5) * 0.0625, (y + 0.5) * 0.0625, (z + 0.5) * 0.0625),
            ) - origin,
        )
    };
    let mut rays = Vec::new();
    for z in (0..48).step_by(3) {
        for x in (0..48).step_by(3) {
            rays.push(target(x as f64, 0.0, z as f64));
        }
    }
    for y in (1..32).step_by(2) {
        rays.push(target(8.0, y as f64, 40.0));
    }
    for x in (4..44).step_by(2) {
        rays.push(target(x as f64, 20.0, 12.0));
    }
    rays.extend([Vec3d::new(0.0, 1.0, 0.0), Vec3d::new(-1.0, 0.0, 0.0)]);
    for direction in rays {
        let ray = Ray { origin, direction };
        same(
            trace_exact_hierarchy(&world, &coords, anchor, &roots, ray),
            trace_brute_force_lod0(&world, &coords, anchor, &roots, ray),
        );
    }
}
#[test]
fn curved_distant_geometry_is_not_flat() {
    let mut world = empty();
    for z in 0..16 {
        for x in 0..16 {
            world.set_voxel(p(160000 + x, 0, z), Voxel::Solid);
        }
    }
    let coords = WorldCoordinateSystem::default();
    let anchor = HorizontalAnchor::default();
    let roots = [k(0, 10000, 0, 0)];
    let centre = coords.map(
        anchor,
        Vec3d::new(160008.0 * 0.0625, 0.5 * 0.0625, 8.0 * 0.0625),
    );
    assert!(centre.y < -7.0);
    let origin = Vec3d::new(0.0, 2.0, 0.0);
    let ray = Ray {
        origin,
        direction: normal(centre - origin),
    };
    let hit = trace_exact_hierarchy(&world, &coords, anchor, &roots, ray);
    assert!(hit.is_some());
    same(
        hit,
        trace_brute_force_lod0(&world, &coords, anchor, &roots, ray),
    );
}
#[test]
fn tied_crossings_and_axis_aligned_entry() {
    let coords = WorldCoordinateSystem::default();
    let anchor = HorizontalAnchor { x: 0.5, z: 0.5 };
    let roots = [k(0, 0, 0, 0)];
    let b = coords.orient_brick(
        anchor,
        LogicalBounds {
            minimum: Vec3d::default(),
            maximum: Vec3d::new(1.0, 1.0, 1.0),
        },
    );
    let edge = 0.0625;
    let mut world = empty();
    world.set_voxel(p(1, 0, 0), Voxel::Solid);
    let ray = Ray {
        origin: from_local(
            b.frame,
            Vec3d::new(-0.5 - edge, -0.5 - edge, -0.5 + edge * 0.5),
        ),
        direction: normal(b.frame.x_axis + b.frame.y_axis),
    };
    assert!(trace_exact_hierarchy(&world, &coords, anchor, &roots, ray).is_none());
    for xs in [-1, 1] {
        for ys in [-1, 1] {
            for zs in [-1, 1] {
                let (x, y, z) = (
                    if xs > 0 { 0 } else { 15 },
                    if ys > 0 { 0 } else { 15 },
                    if zs > 0 { 0 } else { 15 },
                );
                let mut world = empty();
                world.set_voxel(p(x + xs, y, z), Voxel::Solid);
                let ray = Ray {
                    origin: from_local(
                        b.frame,
                        Vec3d::new(
                            -xs as f64 * (0.5 + edge),
                            -ys as f64 * (0.5 + edge),
                            -zs as f64 * (0.5 + edge),
                        ),
                    ),
                    direction: normal(
                        b.frame.x_axis * xs as f64
                            + b.frame.y_axis * ys as f64
                            + b.frame.z_axis * zs as f64,
                    ),
                };
                assert!(trace_exact_hierarchy(&world, &coords, anchor, &roots, ray).is_none());
            }
        }
    }
    let mut world = empty();
    world.set_voxel(p(0, 0, 0), Voxel::Solid);
    let ray = Ray {
        origin: from_local(
            b.frame,
            Vec3d::new(-0.5 - edge, -0.5 + edge * 0.5, -0.5 + edge * 0.5),
        ),
        direction: b.frame.x_axis,
    };
    assert_eq!(
        trace_exact_hierarchy(&world, &coords, anchor, &roots, ray)
            .unwrap()
            .voxel,
        p(0, 0, 0)
    );
    let anchor = HorizontalAnchor { x: -0.5, z: -0.5 };
    let b = coords.orient_brick(
        anchor,
        LogicalBounds {
            minimum: Vec3d::new(-1.0, -1.0, -1.0),
            maximum: Vec3d::default(),
        },
    );
    let mut world = empty();
    world.set_voxel(p(-1, -1, -1), Voxel::Solid);
    let ray = Ray {
        origin: from_local(b.frame, Vec3d::new(0.5 + edge, 0.5 + edge, 0.5 + edge)),
        direction: normal((b.frame.x_axis + b.frame.y_axis + b.frame.z_axis) * -1.0),
    };
    assert_eq!(
        trace_exact_hierarchy(&world, &coords, anchor, &[k(0, -1, -1, -1)], ray)
            .unwrap()
            .voxel,
        p(-1, -1, -1)
    );
    // Near-zero direction components (< 1e-14) must not produce NaN/Inf in DDA stepping.
    let mut world = empty();
    world.set_voxel(p(3, 0, 0), Voxel::Solid);
    let anchor = HorizontalAnchor::default();
    let b = coords.orient_brick(anchor, logical_bounds_in_metres(k(0, 0, 0, 0)));
    let near_parallel = normal(b.frame.x_axis + b.frame.y_axis * 1e-16);
    let ray = Ray {
        origin: from_local(
            b.frame,
            Vec3d::new(-0.5 - edge, -0.5 + edge * 0.5, -0.5 + edge * 0.5),
        ),
        direction: near_parallel,
    };
    assert_eq!(
        trace_exact_hierarchy(&world, &coords, anchor, &[k(0, 0, 0, 0)], ray)
            .unwrap()
            .voxel,
        p(3, 0, 0)
    );
}
