use jord::world_coordinates::*;
fn near(a: f64, b: f64, t: f64) {
    assert!((a - b).abs() <= t, "{a} != {b}, tolerance {t}");
}
#[test]
fn camera_relative_sphere_and_horizon() {
    let c = WorldCoordinateSystem::default();
    assert_eq!(c.voxel_edge_length(), 0.0625);
    assert_eq!(c.planet_radius(), 6_371_000.0);
    let a = HorizontalAnchor {
        x: 123.0,
        z: -456.0,
    };
    assert_eq!(
        c.map(a, Vec3d::new(123.0, 19.0, -456.0)),
        Vec3d::new(0.0, 19.0, 0.0)
    );
    let p = c.map(a, Vec3d::new(a.x + 10000.0, 0.0, a.z));
    let theta = 10000.0 / c.planet_radius();
    near(p.x, c.planet_radius() * theta.sin(), 1e-9);
    near(
        p.y,
        -2.0 * c.planet_radius() * (theta * 0.5).sin().powi(2),
        1e-12,
    );
    let shifted = HorizontalAnchor {
        x: a.x + 9e12,
        z: a.z - 7e12,
    };
    let q = c.map(shifted, Vec3d::new(shifted.x + 10000.0, 0.0, shifted.z));
    near(p.x, q.x, 1e-3);
    near(p.y, q.y, 1e-6);
    near(p.z, q.z, 1e-3);
    assert_eq!(c.horizon_angle(0.0), 0.0);
    near(c.horizon_angle(1.7) * c.planet_radius(), 4654.18, 0.1);
    assert!(c.horizon_angle(1000.0) > c.horizon_angle(1.7));
    near(
        c.visible_surface_radius(0.0, 1000.0, 0.0),
        c.horizon_angle(1000.0) * c.planet_radius(),
        1e-9,
    );
    let b = LogicalBounds {
        minimum: Vec3d::new(5000.0, -10.0, -1.0),
        maximum: Vec3d::new(5002.0, 0.0, 1.0),
    };
    assert!(!c.might_be_visible(a, 1.7, b, [0.0, 0.0]));
    assert!(c.might_be_visible(a, -2.0, b, [0.0, 0.0]));
    assert!(c.might_be_visible(
        a,
        1.7,
        LogicalBounds {
            maximum: Vec3d::new(5002.0, 1000.0, 1.0),
            ..b
        },
        [0.0, 1000.0]
    ));
}

#[test]
fn horizon_uses_solid_floor_and_surface_height_instead_of_page_height() {
    let c = WorldCoordinateSystem::default();
    let a = HorizontalAnchor::default();
    let b = LogicalBounds {
        minimum: Vec3d::new(10000.0, -131072.0, -1.0),
        maximum: Vec3d::new(10001.0, 0.0, 1.0),
    };
    // A valley below reference elevation does not contain a solid sphere at y=0.
    assert!(c.might_be_visible(a, -2.0, b, [-16.0, 34.0]));
    assert!(c.visible_surface_radius(-2.0, 0.0, -16.0) > 20000.0);
    let distant = LogicalBounds {
        minimum: Vec3d::new(100000.0, 0.0, -1.0),
        maximum: Vec3d::new(231072.0, 131072.0, 1.0),
    };
    assert!(!c.might_be_visible(a, 40.0, distant, [-16.0, 34.0]));
    assert!(c.might_be_visible(a, 40.0, distant, [-16.0, 1000.0]));
    assert!(c.might_be_visible(a, 40.0, distant, [-c.planet_radius(), 34.0]));
    assert!(c.might_be_visible(a, -20.0, distant, [-16.0, 34.0]));
}
#[test]
fn curved_parent_contains_all_children() {
    let c = WorldCoordinateSystem::default();
    let a = HorizontalAnchor {
        x: 123.0,
        z: -456.0,
    };
    let parent = LogicalBounds {
        minimum: Vec3d::new(a.x + 20000.0, -32.0, a.z + 15000.0),
        maximum: Vec3d::new(a.x + 20256.0, 224.0, a.z + 15256.0),
    };
    let outer = c.conservative_bounds(a, parent);
    let mid = (parent.minimum + parent.maximum) * 0.5;
    for i in 0..8 {
        let child = LogicalBounds {
            minimum: Vec3d::new(
                if i & 1 == 0 { parent.minimum.x } else { mid.x },
                if i & 2 == 0 { parent.minimum.y } else { mid.y },
                if i & 4 == 0 { parent.minimum.z } else { mid.z },
            ),
            maximum: Vec3d::new(
                if i & 1 == 0 { mid.x } else { parent.maximum.x },
                if i & 2 == 0 { mid.y } else { parent.maximum.y },
                if i & 4 == 0 { mid.z } else { parent.maximum.z },
            ),
        };
        let inner = c.conservative_bounds(a, child);
        assert!(
            inner.minimum.x >= outer.minimum.x
                && inner.maximum.x <= outer.maximum.x
                && inner.minimum.y >= outer.minimum.y
                && inner.maximum.y <= outer.maximum.y
                && inner.minimum.z >= outer.minimum.z
                && inner.maximum.z <= outer.maximum.z
        );
    }
}

#[test]
fn large_bricks_keep_nonnegative_monotonic_curvature_error() {
    let c = WorldCoordinateSystem::default();
    let a = HorizontalAnchor::default();
    let mut previous = 0.0;
    for lod in 10..=30 {
        let edge = (1u64 << lod) as f64;
        let brick = c.orient_brick(
            a,
            LogicalBounds {
                minimum: Vec3d::new(0.0, 0.0, 0.0),
                maximum: Vec3d::new(edge, edge, edge),
            },
        );
        assert!(
            brick.curvature_error.is_finite() && brick.curvature_error >= previous,
            "LOD {lod}: curvature_error {} dropped below {previous}",
            brick.curvature_error
        );
        previous = brick.curvature_error;
    }
}
