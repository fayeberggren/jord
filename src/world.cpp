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

std::int64_t region_axis(std::int64_t chunk_axis)
{
    const std::int64_t quotient = chunk_axis / region_edge_chunks;
    const std::int64_t remainder = chunk_axis % region_edge_chunks;
    return quotient - static_cast<std::int64_t>(remainder < 0);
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

std::span<const Voxel, chunk_voxel_count> Chunk::voxels() const
{
    return voxels_;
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

ChunkAddress World::address_of(ChunkPosition position)
{
    const RegionPosition region{
        region_axis(position.x),
        region_axis(position.y),
        region_axis(position.z),
    };
    return {
        .region = region,
        .local = {
            static_cast<std::int32_t>(position.x - region.x * region_edge_chunks),
            static_cast<std::int32_t>(position.y - region.y * region_edge_chunks),
            static_cast<std::int32_t>(position.z - region.z * region_edge_chunks),
        },
    };
}

void World::place_chunk(ChunkPosition position, Voxel fill)
{
    const ChunkAddress address = address_of(position);
    regions_[address.region].chunks_.try_emplace(address.local, fill);
}

}
