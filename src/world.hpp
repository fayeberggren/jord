#pragma once

#include "terrain.hpp"

#include <array>
#include <compare>
#include <cstddef>
#include <cstdint>
#include <map>
#include <span>

namespace jord {

inline constexpr std::int32_t chunk_edge_voxels = 64;
inline constexpr std::int32_t region_edge_chunks = 8;
inline constexpr std::size_t chunk_voxel_count =
    static_cast<std::size_t>(chunk_edge_voxels)
    * static_cast<std::size_t>(chunk_edge_voxels)
    * static_cast<std::size_t>(chunk_edge_voxels);
inline constexpr std::size_t region_chunk_count =
    static_cast<std::size_t>(region_edge_chunks)
    * static_cast<std::size_t>(region_edge_chunks)
    * static_cast<std::size_t>(region_edge_chunks);

enum class Voxel : std::uint8_t {
    air,
    solid,
};

enum class TerrainGeneration : std::uint8_t {
    empty,
    procedural,
};

struct VoxelCoordinate {
    std::int64_t x;
    std::int64_t y;
    std::int64_t z;

    auto operator<=>(const VoxelCoordinate&) const = default;
};

struct VoxelPosition {
    std::int32_t x;
    std::int32_t y;
    std::int32_t z;
};

struct ChunkPosition {
    std::int64_t x;
    std::int64_t y;
    std::int64_t z;

    auto operator<=>(const ChunkPosition&) const = default;
};

struct RegionPosition {
    std::int64_t x;
    std::int64_t y;
    std::int64_t z;

    auto operator<=>(const RegionPosition&) const = default;
};

struct LocalChunkPosition {
    std::int32_t x;
    std::int32_t y;
    std::int32_t z;

    auto operator<=>(const LocalChunkPosition&) const = default;
};

struct ChunkAddress {
    RegionPosition region;
    LocalChunkPosition local;
};

class Chunk {
public:
    explicit Chunk(Voxel fill);

    [[nodiscard]] Voxel at(VoxelPosition position) const;
    [[nodiscard]] bool filled() const;
    [[nodiscard]] std::span<const Voxel, chunk_voxel_count> voxels() const;

    void set(VoxelPosition position, Voxel voxel);

private:
    std::array<Voxel, chunk_voxel_count> voxels_;
};

class Region {
public:
    [[nodiscard]] std::size_t chunk_count() const;

private:
    std::map<LocalChunkPosition, Chunk> chunks_;

    friend class World;
};

class World {
public:
    explicit World(TerrainGeneration terrain_generation = TerrainGeneration::procedural,
                   std::uint32_t world_seed = terrain_constants::default_world_seed);

    [[nodiscard]] std::size_t region_count() const;
    [[nodiscard]] std::size_t chunk_count() const;
    [[nodiscard]] const Chunk* chunk_at(ChunkPosition position) const;
    [[nodiscard]] static ChunkAddress address_of(ChunkPosition position);
    [[nodiscard]] Voxel voxel_at(VoxelCoordinate position) const;
    [[nodiscard]] Voxel generated_voxel_at(VoxelCoordinate position) const;
    [[nodiscard]] TerrainGeneration terrain_generation() const;
    [[nodiscard]] std::uint32_t world_seed() const;
    [[nodiscard]] std::uint64_t revision() const;
    [[nodiscard]] const std::map<VoxelCoordinate, Voxel>& edits() const;
    [[nodiscard]] const std::map<VoxelCoordinate, std::uint64_t>& change_revisions() const;

    bool set_voxel(VoxelCoordinate position, Voxel voxel);

private:
    TerrainGeneration terrain_generation_;
    std::uint32_t world_seed_;
    std::uint64_t revision_{1};
    std::map<RegionPosition, Region> regions_;
    std::map<VoxelCoordinate, Voxel> edits_;
    std::map<VoxelCoordinate, std::uint64_t> change_revisions_;

    void place_chunk(ChunkPosition position, Voxel fill);
    [[nodiscard]] Chunk* mutable_chunk_at(ChunkPosition position);
};

}
