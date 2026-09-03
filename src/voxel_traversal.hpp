#pragma once

#include "voxel_hierarchy.hpp"
#include "world_coordinates.hpp"

#include <limits>
#include <span>

namespace jord {

struct Ray {
    Vec3d origin;
    Vec3d direction;
};

struct FirstHit {
    bool hit{};
    double distance{std::numeric_limits<double>::infinity()};
    Vec3d normal{};
    VoxelCoordinate voxel{};
    PageKey brick{};
};

[[nodiscard]] FirstHit trace_exact_hierarchy(const World& world,
                                             const WorldCoordinateSystem& coordinates,
                                             HorizontalAnchor anchor,
                                             std::span<const PageKey> roots,
                                             Ray ray);

[[nodiscard]] FirstHit trace_brute_force_lod0(const World& world,
                                              const WorldCoordinateSystem& coordinates,
                                              HorizontalAnchor anchor,
                                              std::span<const PageKey> roots,
                                              Ray ray);

}
