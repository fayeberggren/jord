#include "terrain.hpp"
#include "world.hpp"

#include <algorithm>
#include <array>
#include <bit>
#include <cstdint>
#include <iostream>
#include <limits>
#include <string_view>

namespace {

bool expect(bool condition, std::string_view message)
{
    if (!condition) {
        std::cerr << message << '\n';
    }
    return condition;
}

}

int main()
{
    using namespace jord;

    bool valid = true;
    const World terrain;
    valid &= expect(terrain.terrain_generation() == TerrainGeneration::procedural,
                    "The default world must use procedural terrain");
    valid &= expect(terrain.generated_voxel_at({0, -512, 0}) == Voxel::solid
                        && terrain.generated_voxel_at({0, 1024, 0}) == Voxel::air,
                    "Procedural terrain must have a bounded solid surface");

    const World empty(TerrainGeneration::empty);
    valid &= expect(empty.generated_voxel_at({0, -512, 0}) == Voxel::air
                        && empty.generated_voxel_at({0, 512, 0}) == Voxel::air,
                    "The focused empty world must remain empty");

    World edited_terrain;
    const VoxelCoordinate generated_solid{0, -512, 0};
    const VoxelCoordinate generated_air{0, 1024, 0};
    valid &= expect(edited_terrain.set_voxel(generated_solid, Voxel::air)
                        && edited_terrain.voxel_at(generated_solid) == Voxel::air
                        && !edited_terrain.set_voxel(generated_solid, Voxel::air),
                    "A sparse air edit must override generated terrain idempotently");
    valid &= expect(edited_terrain.set_voxel(generated_air, Voxel::solid)
                        && edited_terrain.voxel_at(generated_air) == Voxel::solid
                        && !edited_terrain.set_voxel(generated_air, Voxel::solid),
                    "A sparse solid edit must override generated terrain idempotently");

    const float known_height = terrain_height_voxels(
        split_coordinate(12'345), split_coordinate(-67'890), terrain.world_seed());
    valid &= expect(std::bit_cast<std::uint32_t>(known_height) == 0x42c93a6bU,
                    "The fixed terrain seed and coordinate must retain its known height");
    const std::array varied_heights{
        terrain_height_voxels(split_coordinate(-3001), split_coordinate(-2759), terrain.world_seed()),
        terrain_height_voxels(split_coordinate(137), split_coordinate(911), terrain.world_seed()),
        terrain_height_voxels(split_coordinate(2803), split_coordinate(-419), terrain.world_seed()),
        terrain_height_voxels(split_coordinate(733), split_coordinate(3621), terrain.world_seed()),
    };
    const auto [minimum_height, maximum_height] = std::ranges::minmax(varied_heights);
    valid &= expect(maximum_height - minimum_height > 32.0F,
                    "The default terrain must vary across horizontal coordinates");

    const SplitCoordinate positive_origin = split_coordinate((std::int64_t{1} << 40) - 16);
    const SplitCoordinate positive_from_left = add_split_coordinate(positive_origin, 16);
    const SplitCoordinate positive_from_right = split_coordinate(std::int64_t{1} << 40);
    valid &= expect(positive_from_left == positive_from_right
                        && terrain_height_voxels(
                               positive_from_left, split_coordinate(31), terrain.world_seed())
                            == terrain_height_voxels(
                                positive_from_right, split_coordinate(31), terrain.world_seed()),
                    "Adjacent positive pages must evaluate one shared coordinate identically");

    const SplitCoordinate negative_from_left = add_split_coordinate(split_coordinate(-32), 16);
    const SplitCoordinate negative_from_right = split_coordinate(-16);
    valid &= expect(negative_from_left == negative_from_right
                        && terrain_height_voxels(
                               negative_from_left, split_coordinate(-17), terrain.world_seed())
                            == terrain_height_voxels(
                                negative_from_right, split_coordinate(-17), terrain.world_seed()),
                    "Adjacent negative pages must evaluate one shared coordinate identically");

    const std::array<std::int64_t, 5> round_trip_values{
        0,
        -1,
        std::numeric_limits<std::int64_t>::min(),
        std::numeric_limits<std::int64_t>::max(),
        std::int64_t{1} << 54,
    };
    for (std::int64_t value : round_trip_values) {
        valid &= expect(join_split_coordinate(split_coordinate(value)) == value,
                        "Split high and low words must round-trip signed 64-bit coordinates");
    }

    valid &= expect(join_split_coordinate(floor_shift_split_coordinate(
                        split_coordinate(-1), terrain_constants::wavelength_128m_shift)) == -1
                        && join_split_coordinate(floor_shift_split_coordinate(
                               split_coordinate(-2048),
                               terrain_constants::wavelength_128m_shift)) == -1
                        && join_split_coordinate(floor_shift_split_coordinate(
                               split_coordinate(-2049),
                               terrain_constants::wavelength_128m_shift)) == -2,
                    "Negative lattice coordinates must use floor semantics");

    constexpr std::int64_t far = std::int64_t{1} << 42;
    const float far_first = terrain_height_voxels(
        split_coordinate(far), split_coordinate(-far), terrain.world_seed());
    const float far_second = terrain_height_voxels(
        split_coordinate(far + 257), split_coordinate(-far), terrain.world_seed());
    const float different_high_word = terrain_height_voxels(
        split_coordinate(far + (std::int64_t{1} << 32)),
        split_coordinate(-far),
        terrain.world_seed());
    valid &= expect(far_first == terrain_height_voxels(
                        split_coordinate(far), split_coordinate(-far), terrain.world_seed())
                        && far_first != far_second
                        && far_first != different_high_word,
                    "Both words of coordinates beyond float precision must remain distinct and deterministic");

    const TerrainHeightEnvelope envelope = terrain_height_envelope_voxels();
    const float height_quantization_step = (envelope.maximum - envelope.minimum)
        / (16.0F * 255.0F);
    const std::uint32_t coarsest_sampled_lod = terrain_constants::wavelength_128m_shift;
    valid &= expect(
        terrain_lod_surface_uncertainty_metres(coarsest_sampled_lod)
            > terrain_lod_omitted_error_metres(coarsest_sampled_lod)
                + height_quantization_step,
        "Sampled terrain LODs must include interpolation uncertainty");
    valid &= expect(
        terrain_lod_surface_uncertainty_metres(coarsest_sampled_lod + 1U)
            == terrain_lod_omitted_error_metres(coarsest_sampled_lod + 1U)
                + height_quantization_step,
        "Constant coarse terrain needs only omitted-detail and quantization uncertainty");
    for (std::int64_t z = -16'384; z <= 16'384; z += 509) {
        for (std::int64_t x = -16'384; x <= 16'384; x += 521) {
            const float height = terrain_height_voxels(
                split_coordinate(x), split_coordinate(z), terrain.world_seed());
            valid &= expect(height >= envelope.minimum && height <= envelope.maximum,
                            "The declared terrain envelope must contain sampled heights");
        }
    }

    return valid ? 0 : 1;
}
