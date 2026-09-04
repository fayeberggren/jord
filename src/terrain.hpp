#pragma once

#include "terrain_constants.hpp"

#include <compare>
#include <cstdint>

namespace jord {

struct SplitCoordinate {
    std::uint32_t low;
    std::uint32_t high;

    auto operator<=>(const SplitCoordinate&) const = default;
};

struct TerrainHeightEnvelope {
    float minimum;
    float maximum;
};

[[nodiscard]] SplitCoordinate split_coordinate(std::int64_t coordinate);
[[nodiscard]] std::int64_t join_split_coordinate(SplitCoordinate coordinate);
[[nodiscard]] SplitCoordinate add_split_coordinate(SplitCoordinate coordinate,
                                                   std::int32_t offset);
[[nodiscard]] SplitCoordinate floor_shift_split_coordinate(SplitCoordinate coordinate,
                                                           std::uint32_t shift);
[[nodiscard]] float terrain_height_voxels(SplitCoordinate x,
                                          SplitCoordinate z,
                                          std::uint32_t seed);
[[nodiscard]] constexpr TerrainHeightEnvelope terrain_height_envelope_voxels()
{
    return {
        .minimum = terrain_constants::minimum_height_voxels,
        .maximum = terrain_constants::maximum_height_voxels,
    };
}
[[nodiscard]] float terrain_lod_omitted_error_metres(std::uint32_t lod);
[[nodiscard]] float terrain_lod_surface_uncertainty_metres(std::uint32_t lod);

}
