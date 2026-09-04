#include "voxel_traversal.hpp"

#include <array>
#include <cmath>
#include <cstdint>
#include <iostream>
#include <string_view>
#include <vector>

namespace {

bool expect(bool condition, std::string_view message)
{
    if (!condition) {
        std::cerr << message << '\n';
    }
    return condition;
}

jord::Vec3d normalised(jord::Vec3d value)
{
    const double magnitude = std::sqrt(value.x * value.x + value.y * value.y + value.z * value.z);
    return value * (1.0 / magnitude);
}

jord::Vec3d world_from_local(const jord::TangentFrame& frame, jord::Vec3d local)
{
    return frame.centre + frame.x_axis * local.x
        + frame.y_axis * local.y + frame.z_axis * local.z;
}

bool same_hit(const jord::FirstHit& hierarchical, const jord::FirstHit& brute_force)
{
    if (hierarchical.hit != brute_force.hit) {
        return false;
    }
    if (!hierarchical.hit) {
        return true;
    }
    return hierarchical.voxel == brute_force.voxel
        && std::abs(hierarchical.distance - brute_force.distance) < 1.0e-9
        && std::abs(hierarchical.normal.x - brute_force.normal.x) < 1.0e-9
        && std::abs(hierarchical.normal.y - brute_force.normal.y) < 1.0e-9
        && std::abs(hierarchical.normal.z - brute_force.normal.z) < 1.0e-9;
}

}

int main()
{
    using namespace jord;

    bool valid = true;
    World world(TerrainGeneration::empty);

    // A checkerboard floor, diagonal stair, one-voxel pole, wire, and cavity wall.
    for (std::int64_t z = 0; z < 48; ++z) {
        for (std::int64_t x = 0; x < 48; ++x) {
            if (((x + z) & 1) == 0) {
                world.set_voxel({x, 0, z}, Voxel::solid);
            }
        }
    }
    for (std::int64_t step = 0; step < 24; ++step) {
        for (std::int64_t y = 1; y <= step / 4 + 1; ++y) {
            world.set_voxel({step, y, step}, Voxel::solid);
        }
    }
    for (std::int64_t y = 1; y < 32; ++y) {
        world.set_voxel({8, y, 40}, Voxel::solid);
    }
    for (std::int64_t x = 4; x < 44; ++x) {
        world.set_voxel({x, 20, 12}, Voxel::solid);
    }
    for (std::int64_t y = 2; y < 18; ++y) {
        for (std::int64_t z = 28; z < 44; ++z) {
            if (!(y > 6 && y < 14 && z > 32 && z < 40)) {
                world.set_voxel({36, y, z}, Voxel::solid);
            }
        }
    }

    const WorldCoordinateSystem coordinates;
    const HorizontalAnchor anchor{.x = 1.5, .z = 1.5};
    const std::vector<PageKey> roots{{.lod = 2, .x = 0, .y = 0, .z = 0}};
    const Vec3d camera{0.0, 3.0, 0.0};
    const auto target_point = [&](double voxel_x, double voxel_y, double voxel_z) {
        return coordinates.map(anchor,
                               {(voxel_x + 0.5) * coordinates.voxel_edge_length(),
                                (voxel_y + 0.5) * coordinates.voxel_edge_length(),
                                (voxel_z + 0.5) * coordinates.voxel_edge_length()});
    };

    std::vector<Ray> rays;
    for (int z = 0; z < 48; z += 3) {
        for (int x = 0; x < 48; x += 3) {
            const Vec3d target = target_point(x, 0, z);
            rays.push_back({.origin = camera, .direction = normalised(target - camera)});
        }
    }
    for (int y = 1; y < 32; y += 2) {
        const Vec3d target = target_point(8, y, 40);
        rays.push_back({.origin = camera, .direction = normalised(target - camera)});
    }
    for (int x = 4; x < 44; x += 2) {
        const Vec3d target = target_point(x, 20, 12);
        rays.push_back({.origin = camera, .direction = normalised(target - camera)});
    }
    rays.push_back({.origin = camera, .direction = normalised({0.0, 1.0, 0.0})});
    rays.push_back({.origin = camera, .direction = normalised({-1.0, 0.0, 0.0})});

    for (const Ray& ray : rays) {
        const FirstHit hierarchical = trace_exact_hierarchy(world, coordinates, anchor, roots, ray);
        const FirstHit brute_force = trace_brute_force_lod0(world, coordinates, anchor, roots, ray);
        valid &= expect(same_hit(hierarchical, brute_force),
                        "Exact hierarchy traversal must match brute-force LOD0 first hits");
    }

    World distant(TerrainGeneration::empty);
    constexpr std::int64_t distant_x = 160'000;
    for (std::int64_t z = 0; z < 16; ++z) {
        for (std::int64_t x = 0; x < 16; ++x) {
            distant.set_voxel({distant_x + x, 0, z}, Voxel::solid);
        }
    }
    const PageKey distant_root{
        .lod = 0,
        .x = distant_x / render_brick_edge,
        .y = 0,
        .z = 0,
    };
    const Vec3d distant_centre = coordinates.map(
        {.x = 0.0, .z = 0.0},
        {(distant_x + 8.0) * coordinates.voxel_edge_length(),
         0.5 * coordinates.voxel_edge_length(),
         8.0 * coordinates.voxel_edge_length()});
    valid &= expect(distant_centre.y < -7.0,
                    "Earth curvature must move distant hit geometry below the flat plane");
    const Ray distant_ray{
        .origin = {0.0, 2.0, 0.0},
        .direction = normalised(distant_centre - Vec3d{0.0, 2.0, 0.0}),
    };
    const std::array distant_roots{distant_root};
    const FirstHit distant_hierarchy = trace_exact_hierarchy(
        distant, coordinates, {.x = 0.0, .z = 0.0}, distant_roots, distant_ray);
    const FirstHit distant_brute = trace_brute_force_lod0(
        distant, coordinates, {.x = 0.0, .z = 0.0}, distant_roots, distant_ray);
    valid &= expect(distant_hierarchy.hit && same_hit(distant_hierarchy, distant_brute),
                    "Curved distant bricks must be intersected in their local tangent frame");

    World tied_crossing_world(TerrainGeneration::empty);
    tied_crossing_world.set_voxel({1, 0, 0}, Voxel::solid);
    const PageKey tied_page{.lod = 0, .x = 0, .y = 0, .z = 0};
    const LogicalBounds tied_logical_bounds{
        .minimum = {0.0, 0.0, 0.0},
        .maximum = {1.0, 1.0, 1.0},
    };
    const OrientedBrick tied_brick = coordinates.orient_brick(
        {.x = 0.5, .z = 0.5}, tied_logical_bounds);
    const double voxel_edge = coordinates.voxel_edge_length();
    const Vec3d tied_origin = world_from_local(
        tied_brick.frame,
        {-tied_brick.half_extent.x - voxel_edge,
         -tied_brick.half_extent.y - voxel_edge,
         -tied_brick.half_extent.z + voxel_edge * 0.5});
    const Ray tied_ray{
        .origin = tied_origin,
        .direction = normalised(tied_brick.frame.x_axis + tied_brick.frame.y_axis),
    };
    const std::array tied_roots{tied_page};
    valid &= expect(!trace_exact_hierarchy(tied_crossing_world,
                                           coordinates,
                                           {.x = 0.5, .z = 0.5},
                                           tied_roots,
                                           tied_ray)
                            .hit,
                    "A tied DDA crossing must not visit a cell touched only at an edge");

    for (int x_sign : {-1, 1}) {
        for (int y_sign : {-1, 1}) {
            for (int z_sign : {-1, 1}) {
                const int entry_x = x_sign > 0 ? 0 : 15;
                const int entry_y = y_sign > 0 ? 0 : 15;
                const int entry_z = z_sign > 0 ? 0 : 15;
                World corner_world(TerrainGeneration::empty);
                corner_world.set_voxel(
                    {entry_x + x_sign, entry_y, entry_z}, Voxel::solid);
                const Vec3d corner_origin = world_from_local(
                    tied_brick.frame,
                    {x_sign > 0 ? -tied_brick.half_extent.x - voxel_edge
                                : tied_brick.half_extent.x + voxel_edge,
                     y_sign > 0 ? -tied_brick.half_extent.y - voxel_edge
                                : tied_brick.half_extent.y + voxel_edge,
                     z_sign > 0 ? -tied_brick.half_extent.z - voxel_edge
                                : tied_brick.half_extent.z + voxel_edge});
                const Ray corner_ray{
                    .origin = corner_origin,
                    .direction = normalised(tied_brick.frame.x_axis * x_sign
                                            + tied_brick.frame.y_axis * y_sign
                                            + tied_brick.frame.z_axis * z_sign),
                };
                valid &= expect(!trace_exact_hierarchy(corner_world,
                                                       coordinates,
                                                       {.x = 0.5, .z = 0.5},
                                                       tied_roots,
                                                       corner_ray)
                                    .hit,
                                "Tied DDA crossings must advance every signed axis together");
            }
        }
    }

    World axis_world(TerrainGeneration::empty);
    axis_world.set_voxel({0, 0, 0}, Voxel::solid);
    const Ray axis_ray{
        .origin = world_from_local(
            tied_brick.frame,
            {-tied_brick.half_extent.x - voxel_edge,
             -tied_brick.half_extent.y + voxel_edge * 0.5,
             -tied_brick.half_extent.z + voxel_edge * 0.5}),
        .direction = tied_brick.frame.x_axis,
    };
    valid &= expect(trace_exact_hierarchy(axis_world,
                                          coordinates,
                                          {.x = 0.5, .z = 0.5},
                                          tied_roots,
                                          axis_ray)
                            .voxel
                        == VoxelCoordinate{0, 0, 0},
                    "Zero DDA direction components must retain the occupied entry cell");

    World negative_world(TerrainGeneration::empty);
    negative_world.set_voxel({-1, -1, -1}, Voxel::solid);
    const PageKey negative_page{.lod = 0, .x = -1, .y = -1, .z = -1};
    const LogicalBounds negative_bounds{
        .minimum = {-1.0, -1.0, -1.0},
        .maximum = {0.0, 0.0, 0.0},
    };
    const HorizontalAnchor negative_anchor{.x = -0.5, .z = -0.5};
    const OrientedBrick negative_brick = coordinates.orient_brick(
        negative_anchor, negative_bounds);
    const Ray negative_ray{
        .origin = world_from_local(
            negative_brick.frame,
            {negative_brick.half_extent.x + voxel_edge,
             negative_brick.half_extent.y + voxel_edge,
             negative_brick.half_extent.z + voxel_edge}),
        .direction = normalised((negative_brick.frame.x_axis
                                 + negative_brick.frame.y_axis
                                 + negative_brick.frame.z_axis)
                                * -1.0),
    };
    const std::array negative_roots{negative_page};
    valid &= expect(trace_exact_hierarchy(negative_world,
                                          coordinates,
                                          negative_anchor,
                                          negative_roots,
                                          negative_ray)
                            .voxel
                        == VoxelCoordinate{-1, -1, -1},
                    "DDA entry must preserve negative world coordinates");

    return valid ? 0 : 1;
}
