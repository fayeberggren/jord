#include "world.hpp"

#include <algorithm>
#include <stdexcept>

namespace jord {
namespace {

std::size_t voxel_index(VoxelPosition position)
{
    if (position.x < 0 || position.x >= chunk_edge_voxels
        || position.y < 0 || position.y >= chunk_edge_voxels
        || position.z < 0 || position.z >= chunk_edge_voxels) {
        throw std::out_of_range("Voxel position is outside its chunk");
    }

    return static_cast<std::size_t>(position.x)
        + static_cast<std::size_t>(position.y) * chunk_edge_voxels
        + static_cast<std::size_t>(position.z) * chunk_edge_voxels * chunk_edge_voxels;
}

std::int32_t region_axis(std::int32_t chunk_axis)
{
    const std::int32_t quotient = chunk_axis / region_edge_chunks;
    const std::int32_t remainder = chunk_axis % region_edge_chunks;
    return quotient - static_cast<std::int32_t>(remainder < 0);
}

}

Chunk::Chunk(Voxel fill)
{
    voxels_.fill(fill);
}

Voxel Chunk::at(VoxelPosition position) const
{
    return voxels_[voxel_index(position)];
}

bool Chunk::filled() const
{
    return std::ranges::all_of(voxels_, [](Voxel voxel) {
        return voxel == Voxel::solid;
    });
}

std::size_t Region::chunk_count() const
{
    return chunks_.size();
}

World::World()
{
    place_chunk({0, 0, 0}, Voxel::solid);
}

std::size_t World::region_count() const
{
    return regions_.size();
}

std::size_t World::chunk_count() const
{
    std::size_t count = 0;
    for (const auto& [position, region] : regions_) {
        static_cast<void>(position);
        count += region.chunk_count();
    }
    return count;
}

const Chunk* World::chunk_at(ChunkPosition position) const
{
    const ChunkAddress address = address_of(position);
    const auto region = regions_.find(address.region);
    if (region == regions_.end()) {
        return nullptr;
    }

    const auto chunk = region->second.chunks_.find(address.local);
    return chunk == region->second.chunks_.end() ? nullptr : &chunk->second;
}

std::vector<ChunkPosition> World::filled_chunk_positions() const
{
    std::vector<ChunkPosition> positions;
    positions.reserve(chunk_count());
    for (const auto& [region_position, region] : regions_) {
        for (const auto& [local_position, chunk] : region.chunks_) {
            if (!chunk.filled()) {
                continue;
            }
            positions.push_back({
                region_position.x * region_edge_chunks + local_position.x,
                region_position.y * region_edge_chunks + local_position.y,
                region_position.z * region_edge_chunks + local_position.z,
            });
        }
    }
    return positions;
}

World::ChunkAddress World::address_of(ChunkPosition position)
{
    const RegionPosition region{
        region_axis(position.x),
        region_axis(position.y),
        region_axis(position.z),
    };
    return {
        .region = region,
        .local = {
            position.x - region.x * region_edge_chunks,
            position.y - region.y * region_edge_chunks,
            position.z - region.z * region_edge_chunks,
        },
    };
}

void World::place_chunk(ChunkPosition position, Voxel fill)
{
    const ChunkAddress address = address_of(position);
    regions_[address.region].chunks_.try_emplace(address.local, fill);
}

}
