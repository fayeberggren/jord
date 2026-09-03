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

    return valid ? 0 : 1;
}
