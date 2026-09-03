#include "world.hpp"

#include <algorithm>
#include <iostream>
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
    static_assert(jord::chunk_edge_voxels == 64);
    static_assert(jord::chunk_voxel_count == 64U * 64U * 64U);
    static_assert(jord::region_edge_chunks == 8);
    static_assert(jord::region_chunk_count == 8U * 8U * 8U);

    const jord::World world;
    bool valid = true;
    valid &= expect(world.region_count() == 1, "The initial world must contain one region");
    valid &= expect(world.chunk_count() == 1, "The initial world must contain one chunk");

    const jord::Chunk* origin = world.chunk_at({0, -1, 0});
    valid &= expect(origin != nullptr, "The generated ground chunk below the origin must exist");
    if (origin != nullptr) {
        valid &= expect(origin->filled(), "The origin chunk must be filled");
        valid &= expect(origin->at({0, 0, 0}) == jord::Voxel::solid,
                        "The first voxel in the origin chunk must be solid");
        valid &= expect(origin->at({63, 63, 63}) == jord::Voxel::solid,
                        "The last voxel in the origin chunk must be solid");
        valid &= expect(origin->voxels().size() == jord::chunk_voxel_count,
                        "The origin chunk must expose every voxel to the renderer");
        valid &= expect(std::ranges::all_of(origin->voxels(), [](jord::Voxel voxel) {
                            return voxel == jord::Voxel::solid;
                        }),
                        "The renderer's voxel data must preserve the solid chunk");
    }

    valid &= expect(world.chunk_at({1, 0, 0}) == nullptr,
                    "No second chunk may be populated");
    valid &= expect(world.chunk_at({0, 0, 0}) == nullptr,
                    "No chunk above the origin may be populated");
    valid &= expect(world.chunk_at({0, 0, 1}) == nullptr,
                    "No chunk behind the origin may be populated");

    constexpr std::int64_t large_coordinate = 4'000'000'000LL;
    const jord::ChunkAddress negative = jord::World::address_of({-1, -8, -9});
    valid &= expect(negative.region == jord::RegionPosition{-1, -1, -2},
                    "Negative chunks must use floor division across region boundaries");
    valid &= expect(negative.local == jord::LocalChunkPosition{7, 0, 7},
                    "Negative chunks must retain small non-negative local coordinates");
    const jord::ChunkAddress large = jord::World::address_of(
        {large_coordinate, -large_coordinate, large_coordinate + 7});
    valid &= expect(large.region
                        == jord::RegionPosition{500'000'000, -500'000'000, 500'000'000},
                    "Chunk and region addresses must preserve coordinates beyond 32-bit range");

    jord::World edited(jord::TerrainGeneration::empty);
    constexpr jord::VoxelCoordinate distant_voxel{
        std::int64_t{1} << 50,
        -(std::int64_t{1} << 49),
        (std::int64_t{1} << 48) + 3,
    };
    valid &= expect(edited.set_voxel(distant_voxel, jord::Voxel::solid),
                    "A large-coordinate edit must change authoritative voxel state");
    valid &= expect(edited.voxel_at(distant_voxel) == jord::Voxel::solid,
                    "Exact voxel state must preserve coordinates beyond float precision");
    valid &= expect(!edited.set_voxel(distant_voxel, jord::Voxel::solid),
                    "Repeating an exact voxel edit must be idempotent");

    return valid ? 0 : 1;
}
