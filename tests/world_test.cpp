#include "world.hpp"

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

    const jord::Chunk* origin = world.chunk_at({0, 0, 0});
    valid &= expect(origin != nullptr, "The origin chunk must exist");
    if (origin != nullptr) {
        valid &= expect(origin->filled(), "The origin chunk must be filled");
        valid &= expect(origin->at({0, 0, 0}) == jord::Voxel::solid,
                        "The first voxel in the origin chunk must be solid");
        valid &= expect(origin->at({63, 63, 63}) == jord::Voxel::solid,
                        "The last voxel in the origin chunk must be solid");
    }

    valid &= expect(world.chunk_at({1, 0, 0}) == nullptr,
                    "No second chunk may be populated");
    valid &= expect(world.chunk_at({0, 1, 0}) == nullptr,
                    "No chunk above the origin may be populated");
    valid &= expect(world.chunk_at({0, 0, 1}) == nullptr,
                    "No chunk behind the origin may be populated");

    const auto filled_chunks = world.filled_chunk_positions();
    valid &= expect(filled_chunks.size() == 1,
                    "The renderer must receive exactly one filled chunk");
    valid &= expect(!filled_chunks.empty() && filled_chunks.front() == jord::ChunkPosition{0, 0, 0},
                    "The rendered chunk must be at the origin");
    return valid ? 0 : 1;
}
