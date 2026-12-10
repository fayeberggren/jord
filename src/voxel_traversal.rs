use crate::{
    voxel_hierarchy::*,
    world::{Voxel, VoxelCoordinate, World},
    world_coordinates::*,
};
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub origin: Vec3d,
    pub direction: Vec3d,
}
#[derive(Clone, Copy, Debug)]
pub struct FirstHit {
    pub distance: f64,
    pub normal: Vec3d,
    pub voxel: VoxelCoordinate,
    pub brick: PageKey,
}
pub fn logical_bounds_in_metres(key: PageKey) -> LogicalBounds {
    let b = page_bounds(key);
    let scale = |p: VoxelCoordinate| {
        Vec3d::new(
            p.x as f64 * VOXEL_EDGE_LENGTH,
            p.y as f64 * VOXEL_EDGE_LENGTH,
            p.z as f64 * VOXEL_EDGE_LENGTH,
        )
    };
    LogicalBounds {
        minimum: scale(b.minimum),
        maximum: scale(b.maximum),
    }
}
fn intersect_box(ray: Ray, lo: Vec3d, hi: Vec3d) -> Option<(f64, f64, [i32; 3])> {
    let origins = [ray.origin.x, ray.origin.y, ray.origin.z];
    let directions = [ray.direction.x, ray.direction.y, ray.direction.z];
    let lowers = [lo.x, lo.y, lo.z];
    let uppers = [hi.x, hi.y, hi.z];
    let (mut entry, mut exit) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut normal = [0; 3];
    for a in 0..3 {
        if directions[a].abs() < 1e-14 {
            if origins[a] < lowers[a] || origins[a] > uppers[a] {
                return None;
            }
            continue;
        }
        let first = (lowers[a] - origins[a]) / directions[a];
        let second = (uppers[a] - origins[a]) / directions[a];
        if first.min(second) > entry {
            entry = first.min(second);
            normal = [0; 3];
            normal[a] = if directions[a] > 0.0 { -1 } else { 1 };
        }
        exit = exit.min(first.max(second));
        if entry > exit {
            return None;
        }
    }
    if exit < 0.0 {
        return None;
    }
    if entry < 0.0 {
        entry = 0.0;
        normal = [0; 3];
    }
    Some((entry, exit, normal))
}
fn trace_lod0(
    world: &World,
    coords: &WorldCoordinateSystem,
    anchor: HorizontalAnchor,
    key: PageKey,
    ray: Ray,
) -> Option<FirstHit> {
    let brick = coords.orient_brick(anchor, logical_bounds_in_metres(key));
    let f = brick.frame;
    let local = |v: Vec3d| Vec3d::new(v.dot(f.x_axis), v.dot(f.y_axis), v.dot(f.z_axis));
    let ray = Ray {
        origin: local(ray.origin - f.centre),
        direction: local(ray.direction),
    };
    let lower = brick.half_extent * (-1.0);
    let (mut entry, exit, mut normal) = intersect_box(ray, lower, brick.half_extent)?;
    let entry_position = ray.origin + ray.direction * entry;
    let origins = [ray.origin.x, ray.origin.y, ray.origin.z];
    let directions = [ray.direction.x, ray.direction.y, ray.direction.z];
    let positions = [entry_position.x, entry_position.y, entry_position.z];
    let lower = [lower.x, lower.y, lower.z];
    let step = directions.map(|d| {
        if d.abs() < 1e-14 {
            0
        } else if d > 0.0 {
            1
        } else {
            -1
        }
    });
    let mut voxel = [0i32; 3];
    let mut maximum = [f64::INFINITY; 3];
    let mut delta = [f64::INFINITY; 3];
    for a in 0..3 {
        voxel[a] = ((positions[a] - lower[a]) / VOXEL_EDGE_LENGTH).floor() as i32;
        if step[a] < 0
            && (positions[a] - lower[a] - voxel[a] as f64 * VOXEL_EDGE_LENGTH).abs() < 1e-10
        {
            voxel[a] -= 1;
        }
        voxel[a] = voxel[a].clamp(0, 15);
        if step[a] != 0 {
            let next = lower[a] + (voxel[a] + i32::from(step[a] > 0)) as f64 * VOXEL_EDGE_LENGTH;
            maximum[a] = entry.max((next - origins[a]) / directions[a]);
            delta[a] = (VOXEL_EDGE_LENGTH / directions[a]).abs();
        }
    }
    let b = page_bounds(key);
    for _ in 0..48 {
        let p = VoxelCoordinate {
            x: b.minimum.x + voxel[0] as i64,
            y: b.minimum.y + voxel[1] as i64,
            z: b.minimum.z + voxel[2] as i64,
        };
        if world.voxel_at(p) == Voxel::Solid {
            return Some(FirstHit {
                distance: entry,
                normal: f.x_axis * normal[0] as f64
                    + f.y_axis * normal[1] as f64
                    + f.z_axis * normal[2] as f64,
                voxel: p,
                brick: key,
            });
        }
        let next = maximum[0].min(maximum[1]).min(maximum[2]);
        if next > exit {
            return None;
        }
        let tolerance = (1e-12f64).max(next.abs() * 1e-12);
        entry = entry.max(next);
        normal = [0; 3];
        let mut have_normal = false;
        for a in 0..3 {
            if maximum[a] <= next + tolerance {
                voxel[a] += step[a];
                if !(0..16).contains(&voxel[a]) {
                    return None;
                }
                if !have_normal {
                    normal[a] = -step[a];
                    have_normal = true;
                }
                maximum[a] += delta[a];
            }
        }
    }
    None
}
fn trace(
    world: &World,
    coords: &WorldCoordinateSystem,
    anchor: HorizontalAnchor,
    key: PageKey,
    ray: Ray,
    closest: &mut Option<FirstHit>,
    hierarchy: bool,
) {
    if hierarchy {
        if matches!(
            WorldGenerator::new(world).exact_node(key).payload,
            HierarchyPayload::Empty
        ) {
            return;
        }
        let b = coords.conservative_bounds(anchor, logical_bounds_in_metres(key));
        if intersect_box(ray, b.minimum, b.maximum)
            .is_none_or(|(entry, _, _)| closest.is_some_and(|h| entry > h.distance))
        {
            return;
        }
    }
    if key.lod == 0 {
        if let Some(hit) = trace_lod0(world, coords, anchor, key, ray)
            && closest.is_none_or(|h| hit.distance < h.distance)
        {
            *closest = Some(hit);
        }
    } else {
        for child in child_page_keys(key) {
            trace(world, coords, anchor, child, ray, closest, hierarchy);
        }
    }
}
pub fn trace_exact_hierarchy(
    world: &World,
    coords: &WorldCoordinateSystem,
    anchor: HorizontalAnchor,
    roots: &[PageKey],
    ray: Ray,
) -> Option<FirstHit> {
    let mut closest = None;
    for root in roots {
        trace(world, coords, anchor, *root, ray, &mut closest, true);
    }
    closest
}
pub fn trace_brute_force_lod0(
    world: &World,
    coords: &WorldCoordinateSystem,
    anchor: HorizontalAnchor,
    roots: &[PageKey],
    ray: Ray,
) -> Option<FirstHit> {
    let mut closest = None;
    for root in roots {
        trace(world, coords, anchor, *root, ray, &mut closest, false);
    }
    closest
}
