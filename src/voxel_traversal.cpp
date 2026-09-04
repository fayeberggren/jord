#include "voxel_traversal.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <variant>

namespace jord {
namespace {

double dot(Vec3d left, Vec3d right)
{
    return left.x * right.x + left.y * right.y + left.z * right.z;
}

Vec3d world_from_local(const TangentFrame& frame, Vec3d local)
{
    return frame.x_axis * local.x + frame.y_axis * local.y + frame.z_axis * local.z;
}

LogicalBounds logical_bounds_in_metres(PageKey key,
                                       const WorldCoordinateSystem& coordinates)
{
    const VoxelBounds bounds = page_bounds(key);
    const double scale = coordinates.voxel_edge_length();
    return {
        .minimum = {static_cast<double>(bounds.minimum.x) * scale,
                    static_cast<double>(bounds.minimum.y) * scale,
                    static_cast<double>(bounds.minimum.z) * scale},
        .maximum = {static_cast<double>(bounds.maximum.x) * scale,
                    static_cast<double>(bounds.maximum.y) * scale,
                    static_cast<double>(bounds.maximum.z) * scale},
    };
}

bool intersect_axis(double origin,
                    double direction,
                    double lower,
                    double upper,
                    std::size_t axis,
                    double& entry,
                    double& exit,
                    std::array<int, 3>& entry_normal)
{
    if (std::abs(direction) < 1.0e-14) {
        return origin >= lower && origin <= upper;
    }
    const double first = (lower - origin) / direction;
    const double second = (upper - origin) / direction;
    const double axis_entry = std::min(first, second);
    const double axis_exit = std::max(first, second);
    if (axis_entry > entry) {
        entry = axis_entry;
        entry_normal = {};
        entry_normal[axis] = direction > 0.0 ? -1 : 1;
    }
    exit = std::min(exit, axis_exit);
    return entry <= exit;
}

bool intersect_box(Vec3d origin,
                   Vec3d direction,
                   Vec3d lower,
                   Vec3d upper,
                   double& entry,
                   double& exit,
                   std::array<int, 3>& entry_normal)
{
    entry = -std::numeric_limits<double>::infinity();
    exit = std::numeric_limits<double>::infinity();
    const std::array origins{origin.x, origin.y, origin.z};
    const std::array directions{direction.x, direction.y, direction.z};
    const std::array lowers{lower.x, lower.y, lower.z};
    const std::array uppers{upper.x, upper.y, upper.z};
    for (std::size_t axis = 0; axis < 3; ++axis) {
        if (!intersect_axis(origins[axis],
                            directions[axis],
                            lowers[axis],
                            uppers[axis],
                            axis,
                            entry,
                            exit,
                            entry_normal)) {
            return false;
        }
    }
    if (exit < 0.0) {
        return false;
    }
    if (entry < 0.0) {
        entry = 0.0;
        entry_normal = {};
    }
    return exit >= entry;
}

bool intersects_conservative_bounds(Ray ray, CurvedBounds bounds, double maximum_distance)
{
    double entry = 0.0;
    double exit = 0.0;
    std::array<int, 3> normal{};
    return intersect_box(ray.origin,
                         ray.direction,
                         bounds.minimum,
                         bounds.maximum,
                         entry,
                         exit,
                         normal)
        && entry <= maximum_distance;
}

FirstHit trace_lod0_brick(const World& world,
                          const WorldCoordinateSystem& coordinates,
                          HorizontalAnchor anchor,
                          PageKey key,
                          Ray ray)
{
    const LogicalBounds logical_bounds = logical_bounds_in_metres(key, coordinates);
    const OrientedBrick brick = coordinates.orient_brick(anchor, logical_bounds);
    const Vec3d from_centre = ray.origin - brick.frame.centre;
    const Vec3d local_origin{
        dot(from_centre, brick.frame.x_axis),
        dot(from_centre, brick.frame.y_axis),
        dot(from_centre, brick.frame.z_axis),
    };
    const Vec3d local_direction{
        dot(ray.direction, brick.frame.x_axis),
        dot(ray.direction, brick.frame.y_axis),
        dot(ray.direction, brick.frame.z_axis),
    };
    const Vec3d lower = brick.half_extent * -1.0;
    const Vec3d upper = brick.half_extent;
    double entry = 0.0;
    double exit = 0.0;
    std::array<int, 3> entry_normal{};
    if (!intersect_box(local_origin,
                       local_direction,
                       lower,
                       upper,
                       entry,
                       exit,
                       entry_normal)) {
        return {};
    }

    const double cell_edge = coordinates.voxel_edge_length();
    const Vec3d entry_position = local_origin + local_direction * entry;
    std::array<int, 3> step{
        local_direction.x > 0.0 ? 1 : local_direction.x < 0.0 ? -1 : 0,
        local_direction.y > 0.0 ? 1 : local_direction.y < 0.0 ? -1 : 0,
        local_direction.z > 0.0 ? 1 : local_direction.z < 0.0 ? -1 : 0,
    };
    const std::array position{entry_position.x, entry_position.y, entry_position.z};
    const std::array local_lower{lower.x, lower.y, lower.z};
    std::array<int, 3> voxel{};
    for (std::size_t axis = 0; axis < 3; ++axis) {
        voxel[axis] = static_cast<int>(std::floor(
            (position[axis] - local_lower[axis]) / cell_edge));
        if (step[axis] < 0) {
            const double boundary = local_lower[axis] + voxel[axis] * cell_edge;
            if (std::abs(position[axis] - boundary) < 1.0e-10) {
                --voxel[axis];
            }
        }
        voxel[axis] = std::clamp(voxel[axis], 0, static_cast<int>(render_brick_edge - 1));
    }

    const std::array origins{local_origin.x, local_origin.y, local_origin.z};
    const std::array directions{local_direction.x, local_direction.y, local_direction.z};
    std::array<double, 3> maximum_t{};
    std::array<double, 3> delta_t{};
    for (std::size_t axis = 0; axis < 3; ++axis) {
        if (step[axis] == 0) {
            maximum_t[axis] = std::numeric_limits<double>::infinity();
            delta_t[axis] = std::numeric_limits<double>::infinity();
            continue;
        }
        const double next_boundary = local_lower[axis]
            + (voxel[axis] + (step[axis] > 0 ? 1 : 0)) * cell_edge;
        maximum_t[axis] = std::max(
            entry, (next_boundary - origins[axis]) / directions[axis]);
        delta_t[axis] = std::abs(cell_edge / directions[axis]);
    }

    const VoxelBounds voxel_bounds = page_bounds(key);
    std::array<int, 3> surface_normal = entry_normal;
    for (std::int64_t visited = 0; visited < render_brick_edge * 3; ++visited) {
        const VoxelCoordinate global_voxel{
            voxel_bounds.minimum.x + voxel[0],
            voxel_bounds.minimum.y + voxel[1],
            voxel_bounds.minimum.z + voxel[2],
        };
        if (world.voxel_at(global_voxel) == Voxel::solid) {
            const Vec3d local_normal{
                static_cast<double>(surface_normal[0]),
                static_cast<double>(surface_normal[1]),
                static_cast<double>(surface_normal[2]),
            };
            return {
                .hit = true,
                .distance = entry,
                .normal = world_from_local(brick.frame, local_normal),
                .voxel = global_voxel,
                .brick = key,
            };
        }

        const double next_crossing = std::min({maximum_t[0], maximum_t[1], maximum_t[2]});
        if (next_crossing > exit) {
            return {};
        }
        const double tie_tolerance = std::max(1.0e-12, std::abs(next_crossing) * 1.0e-12);
        entry = std::max(entry, next_crossing);
        surface_normal = {};
        bool have_surface_normal = false;
        for (std::size_t axis = 0; axis < 3; ++axis) {
            if (maximum_t[axis] > next_crossing + tie_tolerance) {
                continue;
            }
            voxel[axis] += step[axis];
            if (voxel[axis] < 0 || voxel[axis] >= render_brick_edge) {
                return {};
            }
            if (!have_surface_normal) {
                surface_normal[axis] = -step[axis];
                have_surface_normal = true;
            }
            maximum_t[axis] += delta_t[axis];
        }
    }
    return {};
}

void retain_nearer(FirstHit& closest, FirstHit candidate)
{
    if (candidate.hit && candidate.distance < closest.distance) {
        closest = candidate;
    }
}

void trace_hierarchy_node(const World& world,
                          const WorldGenerator& generator,
                          const WorldCoordinateSystem& coordinates,
                          HorizontalAnchor anchor,
                          PageKey key,
                          Ray ray,
                          FirstHit& closest)
{
    const HierarchyNode node = generator.exact_node(key);
    if (std::holds_alternative<EmptyNode>(node.payload)) {
        return;
    }
    const LogicalBounds logical_bounds = logical_bounds_in_metres(key, coordinates);
    if (!intersects_conservative_bounds(
            ray, coordinates.conservative_bounds(anchor, logical_bounds), closest.distance)) {
        return;
    }
    if (key.lod == 0) {
        retain_nearer(closest, trace_lod0_brick(world, coordinates, anchor, key, ray));
        return;
    }
    for (PageKey child : child_page_keys(key)) {
        trace_hierarchy_node(world, generator, coordinates, anchor, child, ray, closest);
    }
}

void trace_every_lod0_brick(const World& world,
                            const WorldCoordinateSystem& coordinates,
                            HorizontalAnchor anchor,
                            PageKey key,
                            Ray ray,
                            FirstHit& closest)
{
    if (key.lod == 0) {
        retain_nearer(closest, trace_lod0_brick(world, coordinates, anchor, key, ray));
        return;
    }
    for (PageKey child : child_page_keys(key)) {
        trace_every_lod0_brick(world, coordinates, anchor, child, ray, closest);
    }
}

}

FirstHit trace_exact_hierarchy(const World& world,
                               const WorldCoordinateSystem& coordinates,
                               HorizontalAnchor anchor,
                               std::span<const PageKey> roots,
                               Ray ray)
{
    FirstHit closest;
    const WorldGenerator generator(world);
    for (PageKey root : roots) {
        trace_hierarchy_node(world, generator, coordinates, anchor, root, ray, closest);
    }
    return closest;
}

FirstHit trace_brute_force_lod0(const World& world,
                                const WorldCoordinateSystem& coordinates,
                                HorizontalAnchor anchor,
                                std::span<const PageKey> roots,
                                Ray ray)
{
    FirstHit closest;
    for (PageKey root : roots) {
        trace_every_lod0_brick(world, coordinates, anchor, root, ray, closest);
    }
    return closest;
}

}
