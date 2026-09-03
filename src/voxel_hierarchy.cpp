#include "voxel_hierarchy.hpp"

#include "world_coordinates.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <limits>
#include <optional>
#include <stdexcept>

namespace jord {
namespace {

constexpr std::uint32_t occupancy_mask = 0x000000ffU;
constexpr std::uint32_t emissive_shift = 8U;
constexpr std::uint32_t flags_shift = 16U;
constexpr std::uint32_t white_rgba = 0xffffffffU;

std::int64_t floor_divide(std::int64_t numerator, std::int64_t positive_denominator)
{
    const std::int64_t quotient = numerator / positive_denominator;
    const std::int64_t remainder = numerator % positive_denominator;
    return quotient - static_cast<std::int64_t>(remainder < 0);
}

std::int64_t checked_multiply(std::int64_t left, std::int64_t right)
{
    if (right <= 0) {
        throw std::logic_error("Page dimensions must be positive");
    }
    if (left > std::numeric_limits<std::int64_t>::max() / right
        || left < std::numeric_limits<std::int64_t>::min() / right) {
        throw std::overflow_error("Page coordinates exceed the 64-bit logical world");
    }
    return left * right;
}

bool contains(VoxelBounds bounds, VoxelCoordinate point)
{
    return point.x >= bounds.minimum.x && point.x < bounds.maximum.x
        && point.y >= bounds.minimum.y && point.y < bounds.maximum.y
        && point.z >= bounds.minimum.z && point.z < bounds.maximum.z;
}

VoxelBounds expanded_by_one(VoxelBounds bounds)
{
    const auto decrement = [](std::int64_t value) {
        return value == std::numeric_limits<std::int64_t>::min() ? value : value - 1;
    };
    const auto increment = [](std::int64_t value) {
        return value == std::numeric_limits<std::int64_t>::max() ? value : value + 1;
    };
    return {
        .minimum = {decrement(bounds.minimum.x),
                    decrement(bounds.minimum.y),
                    decrement(bounds.minimum.z)},
        .maximum = {increment(bounds.maximum.x),
                    increment(bounds.maximum.y),
                    increment(bounds.maximum.z)},
    };
}

std::optional<VoxelCoordinate> offset_coordinate(VoxelCoordinate position,
                                                 VoxelCoordinate offset)
{
    const auto add = [](std::int64_t value, std::int64_t delta)
        -> std::optional<std::int64_t> {
        if ((delta < 0 && value == std::numeric_limits<std::int64_t>::min())
            || (delta > 0 && value == std::numeric_limits<std::int64_t>::max())) {
            return std::nullopt;
        }
        return value + delta;
    };
    const auto x = add(position.x, offset.x);
    const auto y = add(position.y, offset.y);
    const auto z = add(position.z, offset.z);
    if (!x || !y || !z) {
        return std::nullopt;
    }
    return VoxelCoordinate{*x, *y, *z};
}

VoxelBounds shifted(VoxelBounds bounds, VoxelFace face)
{
    const std::int64_t edge = bounds.maximum.x - bounds.minimum.x;
    VoxelCoordinate delta{};
    switch (face) {
    case VoxelFace::negative_x:
        delta.x = -edge;
        break;
    case VoxelFace::positive_x:
        delta.x = edge;
        break;
    case VoxelFace::negative_y:
        delta.y = -edge;
        break;
    case VoxelFace::positive_y:
        delta.y = edge;
        break;
    case VoxelFace::negative_z:
        delta.z = -edge;
        break;
    case VoxelFace::positive_z:
        delta.z = edge;
        break;
    }
    return {
        .minimum = {bounds.minimum.x + delta.x,
                    bounds.minimum.y + delta.y,
                    bounds.minimum.z + delta.z},
        .maximum = {bounds.maximum.x + delta.x,
                    bounds.maximum.y + delta.y,
                    bounds.maximum.z + delta.z},
    };
}

std::array<VoxelBounds, 8> split_bounds(VoxelBounds bounds)
{
    const VoxelCoordinate middle{
        bounds.minimum.x + (bounds.maximum.x - bounds.minimum.x) / 2,
        bounds.minimum.y + (bounds.maximum.y - bounds.minimum.y) / 2,
        bounds.minimum.z + (bounds.maximum.z - bounds.minimum.z) / 2,
    };
    std::array<VoxelBounds, 8> children;
    for (std::size_t index = 0; index < children.size(); ++index) {
        const bool upper_x = (index & 1U) != 0;
        const bool upper_y = (index & 2U) != 0;
        const bool upper_z = (index & 4U) != 0;
        children[index] = {
            .minimum = {
                upper_x ? middle.x : bounds.minimum.x,
                upper_y ? middle.y : bounds.minimum.y,
                upper_z ? middle.z : bounds.minimum.z,
            },
            .maximum = {
                upper_x ? bounds.maximum.x : middle.x,
                upper_y ? bounds.maximum.y : middle.y,
                upper_z ? bounds.maximum.z : middle.z,
            },
        };
    }
    return children;
}

std::uint8_t flag_bits(FilteredCellFlag flag)
{
    return static_cast<std::uint8_t>(flag);
}

std::uint8_t cell_flags(const FilteredCell& cell)
{
    return static_cast<std::uint8_t>((cell.metadata >> flags_shift) & 0xffU);
}

std::uint32_t make_metadata(std::uint8_t occupancy,
                            std::uint8_t emissive,
                            std::uint8_t flags)
{
    return occupancy | (static_cast<std::uint32_t>(emissive) << emissive_shift)
        | (static_cast<std::uint32_t>(flags) << flags_shift);
}

std::size_t page_cell_index(std::int64_t x, std::int64_t y, std::int64_t z)
{
    return static_cast<std::size_t>(x + y * render_brick_edge
                                    + z * render_brick_edge * render_brick_edge);
}

std::uint8_t average_four(std::uint32_t sum)
{
    return static_cast<std::uint8_t>((sum + 2U) / 4U);
}

bool child_is_on_face(std::size_t child, VoxelFace face)
{
    switch (face) {
    case VoxelFace::negative_x:
        return (child & 1U) == 0;
    case VoxelFace::positive_x:
        return (child & 1U) != 0;
    case VoxelFace::negative_y:
        return (child & 2U) == 0;
    case VoxelFace::positive_y:
        return (child & 2U) != 0;
    case VoxelFace::negative_z:
        return (child & 4U) == 0;
    case VoxelFace::positive_z:
        return (child & 4U) != 0;
    }
    return false;
}

}

std::int64_t cell_edge_voxels(std::uint32_t lod)
{
    if (lod > maximum_lod) {
        throw std::out_of_range("LOD exceeds Jord's supported logical coordinate range");
    }
    return std::int64_t{1} << lod;
}

std::int64_t page_edge_voxels(std::uint32_t lod)
{
    return checked_multiply(render_brick_edge, cell_edge_voxels(lod));
}

VoxelBounds page_bounds(PageKey key)
{
    const std::int64_t edge = page_edge_voxels(key.lod);
    const VoxelCoordinate minimum{
        checked_multiply(key.x, edge),
        checked_multiply(key.y, edge),
        checked_multiply(key.z, edge),
    };
    return {
        .minimum = minimum,
        .maximum = {minimum.x + edge, minimum.y + edge, minimum.z + edge},
    };
}

std::array<PageKey, 8> child_page_keys(PageKey parent)
{
    if (parent.lod == 0) {
        throw std::invalid_argument("LOD0 pages do not have child pages");
    }
    std::array<PageKey, 8> children;
    for (std::size_t index = 0; index < children.size(); ++index) {
        children[index] = {
            .lod = parent.lod - 1,
            .x = parent.x * 2 + static_cast<std::int64_t>(index & 1U),
            .y = parent.y * 2 + static_cast<std::int64_t>((index >> 1U) & 1U),
            .z = parent.z * 2 + static_cast<std::int64_t>((index >> 2U) & 1U),
        };
    }
    return children;
}

std::uint8_t cell_occupancy(const FilteredCell& cell)
{
    return static_cast<std::uint8_t>(cell.metadata & occupancy_mask);
}

std::uint8_t cell_emissive_importance(const FilteredCell& cell)
{
    return static_cast<std::uint8_t>((cell.metadata >> emissive_shift) & 0xffU);
}

std::uint8_t face_coverage(const FilteredCell& cell, VoxelFace face)
{
    const auto shift = static_cast<std::uint32_t>(face) * 4U;
    return static_cast<std::uint8_t>((cell.packed_face_coverage >> shift) & 0xfU);
}

bool cell_has_flag(const FilteredCell& cell, FilteredCellFlag flag)
{
    return (cell_flags(cell) & flag_bits(flag)) != 0;
}

FilteredCell make_exact_empty_cell()
{
    return {
        .metadata = make_metadata(0, 0, flag_bits(FilteredCellFlag::exact_empty)),
    };
}

FilteredCell make_exact_uniform_cell(std::uint8_t exposed_face_mask)
{
    std::uint32_t packed_faces = 0;
    for (std::uint32_t face = 0; face < 6; ++face) {
        if ((exposed_face_mask & (1U << face)) != 0) {
            packed_faces |= 0xfU << (face * 4U);
        }
    }
    return {
        .premultiplied_rgba = exposed_face_mask == 0 ? 0U : white_rgba,
        .geometric_error = 0.0F,
        .packed_face_coverage = packed_faces,
        .metadata = make_metadata(255, 0, flag_bits(FilteredCellFlag::exact_uniform)),
    };
}

FilteredCell reduce_filtered_children(const std::array<FilteredCell, 8>& children,
                                      float child_cell_edge_length)
{
    std::uint32_t occupancy_sum = 0;
    std::uint8_t minimum_occupancy = 255;
    std::uint8_t maximum_occupancy = 0;
    std::uint8_t maximum_emissive = 0;
    float maximum_error = 0.0F;
    bool inherited_variation = false;
    bool inherited_unbounded = false;
    bool all_empty = true;
    bool all_uniform = true;
    std::array<std::uint64_t, 4> colour_sums{};
    std::uint64_t colour_weight = 0;

    for (const FilteredCell& child : children) {
        const std::uint8_t occupancy = cell_occupancy(child);
        occupancy_sum += occupancy;
        minimum_occupancy = std::min(minimum_occupancy, occupancy);
        maximum_occupancy = std::max(maximum_occupancy, occupancy);
        maximum_emissive = std::max(maximum_emissive, cell_emissive_importance(child));
        maximum_error = std::max(maximum_error, child.geometric_error);
        inherited_variation |= cell_has_flag(child, FilteredCellFlag::appearance_variation);
        inherited_unbounded |= cell_has_flag(child, FilteredCellFlag::unbounded_visual_error);
        all_empty &= cell_has_flag(child, FilteredCellFlag::exact_empty);
        all_uniform &= cell_has_flag(child, FilteredCellFlag::exact_uniform);

        std::uint32_t weight = 0;
        for (std::uint32_t face = 0; face < 6; ++face) {
            weight += face_coverage(child, static_cast<VoxelFace>(face));
        }
        colour_weight += weight;
        for (std::uint32_t channel = 0; channel < 4; ++channel) {
            colour_sums[channel] += ((child.premultiplied_rgba >> (channel * 8U)) & 0xffU)
                * static_cast<std::uint64_t>(weight);
        }
    }

    std::uint32_t packed_faces = 0;
    for (std::uint32_t face = 0; face < 6; ++face) {
        std::uint32_t sum = 0;
        const std::size_t axis_bit = std::size_t{1} << (face / 2U);
        const std::size_t front_side = (face & 1U) == 0 ? 0 : axis_bit;
        for (std::size_t child = 0; child < children.size(); ++child) {
            if ((child & axis_bit) != front_side) {
                continue;
            }
            const std::uint32_t front = face_coverage(
                children[child], static_cast<VoxelFace>(face));
            const std::uint32_t behind = face_coverage(
                children[child ^ axis_bit], static_cast<VoxelFace>(face));
            sum += front + ((15U - front) * behind + 7U) / 15U;
        }
        packed_faces |= static_cast<std::uint32_t>(average_four(sum)) << (face * 4U);
    }

    std::uint32_t colour = 0;
    if (colour_weight != 0) {
        for (std::uint32_t channel = 0; channel < 4; ++channel) {
            colour |= static_cast<std::uint32_t>(colour_sums[channel] / colour_weight)
                << (channel * 8U);
        }
    }

    const bool exact_uniform = all_uniform && minimum_occupancy == 255;
    const bool variation = inherited_variation || minimum_occupancy != maximum_occupancy;
    std::uint8_t flags = 0;
    if (all_empty) {
        flags |= flag_bits(FilteredCellFlag::exact_empty);
    }
    if (exact_uniform) {
        flags |= flag_bits(FilteredCellFlag::exact_uniform);
    }
    const bool newly_unbounded_variation = !inherited_variation
        && minimum_occupancy != maximum_occupancy;
    if (variation) {
        flags |= static_cast<std::uint8_t>(
            flag_bits(FilteredCellFlag::appearance_variation)
            | flag_bits(FilteredCellFlag::high_contrast));
    }
    if (inherited_unbounded || newly_unbounded_variation) {
        flags |= flag_bits(FilteredCellFlag::unbounded_visual_error);
    }

    const float reduction_error = variation
        ? child_cell_edge_length * static_cast<float>(std::sqrt(3.0))
        : 0.0F;
    return {
        .premultiplied_rgba = colour,
        .geometric_error = maximum_error + reduction_error,
        .packed_face_coverage = packed_faces,
        .metadata = make_metadata(static_cast<std::uint8_t>((occupancy_sum + 4U) / 8U),
                                  maximum_emissive,
                                  flags),
    };
}

WorldGenerator::WorldGenerator(const World& world)
    : world_(world)
{
}

WorldGenerator::Classification WorldGenerator::classify(VoxelBounds bounds) const
{
    const bool one_voxel = bounds.maximum.x - bounds.minimum.x == 1
        && bounds.maximum.y - bounds.minimum.y == 1
        && bounds.maximum.z - bounds.minimum.z == 1;
    if (one_voxel) {
        return world_.voxel_at(bounds.minimum) == Voxel::air
            ? Classification::empty
            : Classification::uniform;
    }

    Classification result = Classification::empty;
    if (world_.terrain_generation() == TerrainGeneration::procedural) {
        const TerrainHeightEnvelope envelope = terrain_height_envelope_voxels();
        const auto guaranteed_solid_y = static_cast<std::int64_t>(
            std::floor(envelope.minimum - 0.5F));
        const auto possible_solid_y = static_cast<std::int64_t>(
            std::floor(envelope.maximum - 0.5F));
        if (bounds.maximum.y - 1 <= guaranteed_solid_y) {
            result = Classification::uniform;
        } else if (bounds.minimum.y <= possible_solid_y) {
            result = Classification::mixed;
        }
    }
    if (result == Classification::mixed) {
        return result;
    }

    const Voxel expected = result == Classification::uniform ? Voxel::solid : Voxel::air;
    const auto& edits = world_.edits();
    for (auto edit = edits.lower_bound({bounds.minimum.x,
                                        std::numeric_limits<std::int64_t>::min(),
                                        std::numeric_limits<std::int64_t>::min()});
         edit != edits.end() && edit->first.x < bounds.maximum.x;
         ++edit) {
        const auto& [position, voxel] = *edit;
        if (contains(bounds, position) && voxel != expected) {
            return Classification::mixed;
        }
    }
    return result;
}

bool WorldGenerator::has_adjacent_edit(VoxelBounds bounds) const
{
    const VoxelBounds expanded = expanded_by_one(bounds);
    const auto& edits = world_.edits();
    for (auto edit = edits.lower_bound({expanded.minimum.x,
                                        std::numeric_limits<std::int64_t>::min(),
                                        std::numeric_limits<std::int64_t>::min()});
         edit != edits.end() && edit->first.x < expanded.maximum.x;
         ++edit) {
        if (contains(expanded, edit->first) && !contains(bounds, edit->first)) {
            return true;
        }
    }
    return false;
}

std::uint64_t WorldGenerator::revision_for(VoxelBounds bounds) const
{
    bounds = expanded_by_one(bounds);
    std::uint64_t revision = 1;
    const auto& revisions = world_.change_revisions();
    for (auto change = revisions.lower_bound({bounds.minimum.x,
                                              std::numeric_limits<std::int64_t>::min(),
                                              std::numeric_limits<std::int64_t>::min()});
         change != revisions.end() && change->first.x < bounds.maximum.x;
         ++change) {
        const auto& [position, changed_at] = *change;
        if (contains(bounds, position)) {
            revision = std::max(revision, changed_at);
        }
    }
    return revision;
}

HierarchyNode WorldGenerator::exact_node(PageKey key) const
{
    const VoxelBounds bounds = page_bounds(key);
    const std::uint64_t revision = revision_for(bounds);
    Classification classification = classify(bounds);
    if (classification == Classification::uniform && has_adjacent_edit(bounds)) {
        classification = Classification::mixed;
    }
    switch (classification) {
    case Classification::empty:
        return {.key = key, .revision = revision, .payload = EmptyNode{}};
    case Classification::uniform:
        return {.key = key, .revision = revision, .payload = UniformNode{Voxel::solid}};
    case Classification::mixed:
        if (key.lod != 0) {
            return {.key = key,
                    .revision = revision,
                    .payload = MixedNode{child_page_keys(key)}};
        }
        DenseLeafBrick leaf;
        for (std::int64_t z = 0; z < render_brick_edge; ++z) {
            for (std::int64_t y = 0; y < render_brick_edge; ++y) {
                for (std::int64_t x = 0; x < render_brick_edge; ++x) {
                    leaf.voxels[page_cell_index(x, y, z)] = world_.voxel_at({
                        bounds.minimum.x + x,
                        bounds.minimum.y + y,
                        bounds.minimum.z + z,
                    });
                }
            }
        }
        return {.key = key, .revision = revision, .payload = std::move(leaf)};
    }
    throw std::logic_error("Unhandled hierarchy classification");
}

std::uint8_t WorldGenerator::exposed_face_coverage(VoxelBounds bounds,
                                                    std::uint32_t lod,
                                                    VoxelFace face) const
{
    VoxelFace neighbour_face = VoxelFace::positive_x;
    switch (face) {
    case VoxelFace::negative_x:
        neighbour_face = VoxelFace::positive_x;
        break;
    case VoxelFace::positive_x:
        neighbour_face = VoxelFace::negative_x;
        break;
    case VoxelFace::negative_y:
        neighbour_face = VoxelFace::positive_y;
        break;
    case VoxelFace::positive_y:
        neighbour_face = VoxelFace::negative_y;
        break;
    case VoxelFace::negative_z:
        neighbour_face = VoxelFace::positive_z;
        break;
    case VoxelFace::positive_z:
        neighbour_face = VoxelFace::negative_z;
        break;
    }
    return air_coverage_on_face(shifted(bounds, face), lod, neighbour_face);
}

std::uint8_t WorldGenerator::air_coverage_on_face(VoxelBounds bounds,
                                                  std::uint32_t lod,
                                                  VoxelFace face) const
{
    switch (classify(bounds)) {
    case Classification::empty:
        return 15;
    case Classification::uniform:
        return 0;
    case Classification::mixed:
        if (lod == 0) {
            return 15;
        }
        break;
    }

    std::uint32_t sum = 0;
    std::uint32_t count = 0;
    const auto children = split_bounds(bounds);
    for (std::size_t index = 0; index < 8; ++index) {
        if (child_is_on_face(index, face)) {
            sum += air_coverage_on_face(children[index], lod - 1, face);
            ++count;
        }
    }
    return count == 0 ? 0 : static_cast<std::uint8_t>((sum + count / 2U) / count);
}

FilteredCell WorldGenerator::filter_cell(VoxelBounds bounds, std::uint32_t lod) const
{
    switch (classify(bounds)) {
    case Classification::empty:
        return make_exact_empty_cell();
    case Classification::uniform: {
        std::uint8_t exposed_faces = 0;
        for (std::uint32_t face = 0; face < 6; ++face) {
            if (exposed_face_coverage(bounds, lod, static_cast<VoxelFace>(face)) != 0) {
                exposed_faces |= static_cast<std::uint8_t>(1U << face);
            }
        }
        FilteredCell cell = make_exact_uniform_cell(exposed_faces);
        cell.packed_face_coverage = 0;
        for (std::uint32_t face = 0; face < 6; ++face) {
            cell.packed_face_coverage |= static_cast<std::uint32_t>(
                exposed_face_coverage(bounds, lod, static_cast<VoxelFace>(face)))
                << (face * 4U);
        }
        return cell;
    }
    case Classification::mixed:
        if (lod == 0) {
            throw std::logic_error("A single exact voxel cannot have mixed occupancy");
        }
        std::array<FilteredCell, 8> children;
        const auto child_bounds = split_bounds(bounds);
        for (std::size_t index = 0; index < children.size(); ++index) {
            children[index] = filter_cell(child_bounds[index], lod - 1);
        }
        return reduce_filtered_children(
            children,
            static_cast<float>(static_cast<double>(cell_edge_voxels(lod - 1))
                               * WorldCoordinateSystem::default_voxel_edge_length));
    }
    throw std::logic_error("Unhandled filtered-cell classification");
}

FilteredPage WorldGenerator::filtered_page(PageKey key) const
{
    const VoxelBounds bounds = page_bounds(key);
    FilteredPage page{
        .key = key,
        .revision = revision_for(bounds),
        .child_revisions = {},
        .cells = {},
    };
    if (key.lod > 0) {
        const auto children = child_page_keys(key);
        for (std::size_t index = 0; index < children.size(); ++index) {
            page.child_revisions[index] = revision_for(page_bounds(children[index]));
        }
    }

    const std::int64_t cell_edge = cell_edge_voxels(key.lod);
    for (std::int64_t z = 0; z < render_brick_edge; ++z) {
        for (std::int64_t y = 0; y < render_brick_edge; ++y) {
            for (std::int64_t x = 0; x < render_brick_edge; ++x) {
                const VoxelCoordinate minimum{
                    bounds.minimum.x + x * cell_edge,
                    bounds.minimum.y + y * cell_edge,
                    bounds.minimum.z + z * cell_edge,
                };
                page.cells[page_cell_index(x, y, z)] = filter_cell(
                    {
                        .minimum = minimum,
                        .maximum = {minimum.x + cell_edge,
                                    minimum.y + cell_edge,
                                    minimum.z + cell_edge},
                    },
                    key.lod);
            }
        }
    }
    return page;
}

LodBuilder::LodBuilder(World& world)
    : world_(world)
    , generator_(world)
{
}

const FilteredPage& LodBuilder::filtered_page(PageKey key)
{
    const std::uint64_t current_revision = generator_.revision_for(page_bounds(key));
    auto cached = cache_.find(key);
    if (cached != cache_.end() && cached->second.revision == current_revision) {
        return cached->second;
    }
    FilteredPage page = generator_.filtered_page(key);
    if (cached == cache_.end()) {
        return cache_.emplace(key, std::move(page)).first->second;
    }
    cached->second = std::move(page);
    return cached->second;
}

EditInvalidation LodBuilder::edit(VoxelCoordinate position, Voxel voxel)
{
    EditInvalidation invalidation{
        .world_revision = world_.revision(),
        .pages = {},
    };
    if (!world_.set_voxel(position, voxel)) {
        return invalidation;
    }
    invalidation.world_revision = world_.revision();
    constexpr std::array<VoxelCoordinate, 7> offsets{{
        {0, 0, 0},
        {-1, 0, 0},
        {1, 0, 0},
        {0, -1, 0},
        {0, 1, 0},
        {0, 0, -1},
        {0, 0, 1},
    }};
    invalidation.pages.reserve((maximum_lod + 1) * offsets.size());
    for (std::uint32_t lod = 0; lod <= maximum_lod; ++lod) {
        const std::int64_t edge = page_edge_voxels(lod);
        for (VoxelCoordinate offset : offsets) {
            const auto affected = offset_coordinate(position, offset);
            if (!affected) {
                continue;
            }
            invalidation.pages.push_back({
                .lod = lod,
                .x = floor_divide(affected->x, edge),
                .y = floor_divide(affected->y, edge),
                .z = floor_divide(affected->z, edge),
            });
        }
    }
    std::ranges::sort(invalidation.pages);
    const auto unique_end = std::ranges::unique(invalidation.pages).begin();
    invalidation.pages.erase(unique_end, invalidation.pages.end());
    for (PageKey key : invalidation.pages) {
        cache_.erase(key);
    }
    return invalidation;
}

void LodBuilder::clear_cache()
{
    cache_.clear();
}

bool page_revisions_are_compatible(const FilteredPage& parent,
                                   const FilteredPage& child,
                                   std::size_t child_ordinal)
{
    if (parent.key.lod == 0 || child_ordinal >= parent.child_revisions.size()) {
        return false;
    }
    const auto children = child_page_keys(parent.key);
    return children[child_ordinal] == child.key
        && parent.child_revisions[child_ordinal] == child.revision;
}

}
