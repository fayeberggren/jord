#pragma once

#include <array>
#include <compare>
#include <cstddef>
#include <cstdint>
#include <map>
#include <vector>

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

struct VoxelPosition {
    std::int32_t x;
    std::int32_t y;
    std::int32_t z;
};

struct ChunkPosition {
    std::int32_t x;
    std::int32_t y;
    std::int32_t z;

    auto operator<=>(const ChunkPosition&) const = default;
};

class Chunk {
public:
    explicit Chunk(Voxel fill);

    [[nodiscard]] Voxel at(VoxelPosition position) const;
    [[nodiscard]] bool filled() const;

private:
    std::array<Voxel, chunk_voxel_count> voxels_;
};

class Region {
public:
    [[nodiscard]] std::size_t chunk_count() const;

private:
    struct LocalChunkPosition {
        std::int32_t x;
        std::int32_t y;
        std::int32_t z;

        auto operator<=>(const LocalChunkPosition&) const = default;
    };

    std::map<LocalChunkPosition, Chunk> chunks_;

    friend class World;
};

class World {
public:
    World();

    [[nodiscard]] std::size_t region_count() const;
    [[nodiscard]] std::size_t chunk_count() const;
    [[nodiscard]] const Chunk* chunk_at(ChunkPosition position) const;
    [[nodiscard]] std::vector<ChunkPosition> filled_chunk_positions() const;

private:
    struct RegionPosition {
        std::int32_t x;
        std::int32_t y;
        std::int32_t z;

        auto operator<=>(const RegionPosition&) const = default;
    };

    struct ChunkAddress {
        RegionPosition region;
        Region::LocalChunkPosition local;
    };

    std::map<RegionPosition, Region> regions_;

    [[nodiscard]] static ChunkAddress address_of(ChunkPosition position);
    void place_chunk(ChunkPosition position, Voxel fill);
};

}
