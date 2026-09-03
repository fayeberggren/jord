#pragma once

#include "world.hpp"

#include <array>
#include <compare>
#include <cstddef>
#include <cstdint>
#include <map>
#include <variant>
#include <vector>

namespace jord {

inline constexpr std::int64_t render_brick_edge = 16;
inline constexpr std::size_t render_brick_cell_count =
    static_cast<std::size_t>(render_brick_edge * render_brick_edge * render_brick_edge);
inline constexpr std::uint32_t maximum_lod = 30;

struct PageKey {
    std::uint32_t lod;
    std::int64_t x;
    std::int64_t y;
    std::int64_t z;

    auto operator<=>(const PageKey&) const = default;
};

struct VoxelBounds {
    VoxelCoordinate minimum;
    VoxelCoordinate maximum;
};

struct EmptyNode {
    auto operator<=>(const EmptyNode&) const = default;
};

struct UniformNode {
    Voxel voxel;

    auto operator<=>(const UniformNode&) const = default;
};

struct MixedNode {
    std::array<PageKey, 8> children;

    auto operator<=>(const MixedNode&) const = default;
};

struct DenseLeafBrick {
    std::array<Voxel, render_brick_cell_count> voxels;

    auto operator<=>(const DenseLeafBrick&) const = default;
};

using HierarchyPayload = std::variant<EmptyNode, UniformNode, MixedNode, DenseLeafBrick>;

struct HierarchyNode {
    PageKey key;
    std::uint64_t revision;
    HierarchyPayload payload;
};

enum class VoxelFace : std::uint8_t {
    negative_x,
    positive_x,
    negative_y,
    positive_y,
    negative_z,
    positive_z,
};

enum class FilteredCellFlag : std::uint8_t {
    exact_empty = 1U << 0U,
    exact_uniform = 1U << 1U,
    appearance_variation = 1U << 2U,
    high_contrast = 1U << 3U,
    unbounded_visual_error = 1U << 4U,
};

struct FilteredCell {
    std::uint32_t premultiplied_rgba{};
    float geometric_error{};
    std::uint32_t packed_face_coverage{};
    std::uint32_t metadata{};

    auto operator<=>(const FilteredCell&) const = default;
};

static_assert(sizeof(FilteredCell) == 16);

struct FilteredPage {
    PageKey key;
    std::uint64_t revision;
    std::array<std::uint64_t, 8> child_revisions{};
    std::array<FilteredCell, render_brick_cell_count> cells;
};

struct EditInvalidation {
    std::uint64_t world_revision;
    std::vector<PageKey> pages;
};

[[nodiscard]] constexpr std::array<std::uint32_t, 5> mip_dimensions()
{
    return {16, 8, 4, 2, 1};
}

[[nodiscard]] constexpr std::size_t mip_sample_count()
{
    std::size_t count = 0;
    for (std::uint32_t edge : mip_dimensions()) {
        count += static_cast<std::size_t>(edge) * edge * edge;
    }
    return count;
}

[[nodiscard]] std::int64_t cell_edge_voxels(std::uint32_t lod);
[[nodiscard]] std::int64_t page_edge_voxels(std::uint32_t lod);
[[nodiscard]] VoxelBounds page_bounds(PageKey key);
[[nodiscard]] std::array<PageKey, 8> child_page_keys(PageKey parent);
[[nodiscard]] std::uint8_t cell_occupancy(const FilteredCell& cell);
[[nodiscard]] std::uint8_t cell_emissive_importance(const FilteredCell& cell);
[[nodiscard]] std::uint8_t face_coverage(const FilteredCell& cell, VoxelFace face);
[[nodiscard]] bool cell_has_flag(const FilteredCell& cell, FilteredCellFlag flag);
[[nodiscard]] FilteredCell make_exact_empty_cell();
[[nodiscard]] FilteredCell make_exact_uniform_cell(std::uint8_t exposed_face_mask);
[[nodiscard]] FilteredCell reduce_filtered_children(
    const std::array<FilteredCell, 8>& children,
    float child_cell_edge_length);

class WorldGenerator {
public:
    explicit WorldGenerator(const World& world);

    [[nodiscard]] HierarchyNode exact_node(PageKey key) const;
    [[nodiscard]] FilteredPage filtered_page(PageKey key) const;
    [[nodiscard]] std::uint64_t revision_for(VoxelBounds bounds) const;

private:
    enum class Classification : std::uint8_t {
        empty,
        uniform,
        mixed,
    };

    const World& world_;

    [[nodiscard]] Classification classify(VoxelBounds bounds) const;
    [[nodiscard]] bool has_adjacent_edit(VoxelBounds bounds) const;
    [[nodiscard]] FilteredCell filter_cell(VoxelBounds bounds, std::uint32_t lod) const;
    [[nodiscard]] std::uint8_t exposed_face_coverage(VoxelBounds bounds,
                                                     std::uint32_t lod,
                                                     VoxelFace face) const;
    [[nodiscard]] std::uint8_t air_coverage_on_face(VoxelBounds bounds,
                                                   std::uint32_t lod,
                                                   VoxelFace face) const;
};

class LodBuilder {
public:
    explicit LodBuilder(World& world);

    [[nodiscard]] const FilteredPage& filtered_page(PageKey key);
    [[nodiscard]] EditInvalidation edit(VoxelCoordinate position, Voxel voxel);
    void clear_cache();

private:
    World& world_;
    WorldGenerator generator_;
    std::map<PageKey, FilteredPage> cache_;
};

[[nodiscard]] bool page_revisions_are_compatible(const FilteredPage& parent,
                                                  const FilteredPage& child,
                                                  std::size_t child_ordinal);

}
