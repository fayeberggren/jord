#include "voxel_hierarchy.hpp"

#include <algorithm>
#include <array>
#include <cstdint>
#include <iostream>
#include <string_view>
#include <variant>

namespace {

bool expect(bool condition, std::string_view message)
{
    if (!condition) {
        std::cerr << message << '\n';
    }
    return condition;
}

std::size_t cell_index(int x, int y, int z)
{
    return static_cast<std::size_t>(x + y * jord::render_brick_edge
                                    + z * jord::render_brick_edge
                                        * jord::render_brick_edge);
}

}

int main()
{
    using namespace jord;

    bool valid = true;
    static_assert(sizeof(FilteredCell) == 16);
    static_assert(render_brick_edge == 16);
    static_assert(render_brick_cell_count == 16U * 16U * 16U);

    World ground;
    WorldGenerator generator(ground);
    const PageKey empty_key{.lod = 0, .x = 0, .y = 64, .z = 0};
    const PageKey uniform_key{.lod = 0, .x = 0, .y = -64, .z = 0};
    const HierarchyNode empty = generator.exact_node(empty_key);
    const HierarchyNode uniform = generator.exact_node(uniform_key);
    valid &= expect(std::holds_alternative<EmptyNode>(empty.payload),
                    "A page above generated ground must classify as empty");
    valid &= expect(std::holds_alternative<UniformNode>(uniform.payload),
                    "A page below generated ground must classify as exact uniform");

    World bordered_ground;
    const VoxelBounds uniform_bounds = page_bounds(uniform_key);
    bordered_ground.set_voxel(
        {uniform_bounds.minimum.x + 2, uniform_bounds.maximum.y, uniform_bounds.minimum.z + 3},
        Voxel::air);
    const HierarchyNode border_affected = WorldGenerator(bordered_ground).exact_node(uniform_key);
    valid &= expect(std::holds_alternative<DenseLeafBrick>(border_affected.payload),
                    "A neighbouring edit must prevent exact-uniform surface collapse");

    const VoxelCoordinate edited_voxel{
        uniform_bounds.minimum.x + 2,
        uniform_bounds.minimum.y + 14,
        uniform_bounds.minimum.z + 3,
    };
    ground.set_voxel(edited_voxel, Voxel::air);
    const HierarchyNode mixed = generator.exact_node(uniform_key);
    valid &= expect(std::holds_alternative<DenseLeafBrick>(mixed.payload),
                    "A mixed LOD0 page must retain exact dense voxel data");
    const auto& dense = std::get<DenseLeafBrick>(mixed.payload);
    valid &= expect(dense.voxels[cell_index(2, 14, 3)] == Voxel::air,
                    "The dense leaf must preserve the edited voxel");

    const HierarchyNode coarse = generator.exact_node({.lod = 1, .x = 0, .y = 0, .z = 0});
    valid &= expect(std::holds_alternative<MixedNode>(coarse.payload),
                    "A mixed coarse page must identify all eight logical children");
    if (std::holds_alternative<MixedNode>(coarse.payload)) {
        const auto& children = std::get<MixedNode>(coarse.payload).children;
        valid &= expect(children[0] == PageKey{.lod = 0, .x = 0, .y = 0, .z = 0}
                            && children[7] == PageKey{.lod = 0, .x = 1, .y = 1, .z = 1},
                        "Mixed-node children must be contiguous octants in stable order");
    }

    std::array<FilteredCell, 8> child_cells{};
    child_cells[7] = make_exact_uniform_cell(0b001011U);
    const FilteredCell reduced = reduce_filtered_children(child_cells, 0.0625F);
    valid &= expect(cell_occupancy(reduced) == 32,
                    "Parent occupancy must reduce all eight children instead of selecting one");
    valid &= expect(face_coverage(reduced, VoxelFace::positive_x) > 0
                        && face_coverage(reduced, VoxelFace::positive_y) > 0
                        && face_coverage(reduced, VoxelFace::negative_z) == 0,
                    "Parent reduction must retain directional exposed-face coverage");
    valid &= expect(cell_has_flag(reduced, FilteredCellFlag::appearance_variation),
                    "Mixed high-contrast occupancy must force finer perceptual traversal");

    std::array<FilteredCell, 8> covered_surface_children{};
    covered_surface_children.fill(make_exact_empty_cell());
    covered_surface_children[0] = make_exact_uniform_cell(
        1U << static_cast<std::uint32_t>(VoxelFace::positive_y));
    const FilteredCell covered_surface = reduce_filtered_children(
        covered_surface_children, 0.0625F);
    valid &= expect(face_coverage(covered_surface, VoxelFace::positive_y) > 0,
                    "Parent reduction must retain an exposed surface behind an empty child");

    FilteredCell isolated_feature = make_exact_uniform_cell(0b111111U);
    for (std::uint32_t lod = 1; lod <= 8; ++lod) {
        std::array<FilteredCell, 8> sparse_children{};
        sparse_children.fill(make_exact_empty_cell());
        sparse_children[0] = isolated_feature;
        isolated_feature = reduce_filtered_children(
            sparse_children,
            static_cast<float>(cell_edge_voxels(lod - 1)) / 16.0F);
    }
    valid &= expect(!cell_has_flag(isolated_feature, FilteredCellFlag::exact_empty)
                        && cell_has_flag(
                            isolated_feature,
                            FilteredCellFlag::unbounded_visual_error),
                    "A sub-quantisation thin feature must remain non-empty and force refinement");

    constexpr auto dimensions = mip_dimensions();
    static_assert(dimensions == std::array<std::uint32_t, 5>{16, 8, 4, 2, 1});
    static_assert(mip_sample_count() == 4'681);
    valid &= expect(mip_sample_count() - render_brick_cell_count == 585,
                    "A complete 16-cubed mip chain must add the expected one-seventh samples");

    World empty_world(TerrainGeneration::empty);
    LodBuilder builder(empty_world);
    const PageKey boundary_page{.lod = 0, .x = 0, .y = 0, .z = 0};
    const auto verify_internal_face = [&](VoxelCoordinate left, VoxelCoordinate right,
                                          PageKey left_page, int local_x,
                                          std::string_view message) {
        static_cast<void>(builder.edit(left, Voxel::solid));
        static_cast<void>(builder.edit(right, Voxel::solid));
        const FilteredPage& page = builder.filtered_page(left_page);
        const FilteredCell& cell = page.cells[cell_index(local_x,
                                                         static_cast<int>(left.y % 16),
                                                         static_cast<int>(left.z % 16))];
        valid &= expect(face_coverage(cell, VoxelFace::positive_x) == 0, message);
    };
    verify_internal_face({15, 2, 2}, {16, 2, 2}, boundary_page, 15,
                         "Filtering must read across physical page borders");
    verify_internal_face({63, 4, 4}, {64, 4, 4},
                         {.lod = 0, .x = 3, .y = 0, .z = 0}, 15,
                         "Filtering must read across logical chunk borders");
    verify_internal_face({511, 6, 6}, {512, 6, 6},
                         {.lod = 0, .x = 31, .y = 0, .z = 0}, 15,
                         "Filtering must read across logical region borders");

    World updated_border_world(TerrainGeneration::empty);
    LodBuilder updated_border_builder(updated_border_world);
    static_cast<void>(updated_border_builder.edit({15, 2, 2}, Voxel::solid));
    const FilteredCell exposed_before_edit = updated_border_builder
        .filtered_page(boundary_page).cells[cell_index(15, 2, 2)];
    static_cast<void>(updated_border_builder.edit({16, 2, 2}, Voxel::solid));
    const FilteredCell hidden_after_edit = updated_border_builder
        .filtered_page(boundary_page).cells[cell_index(15, 2, 2)];
    valid &= expect(face_coverage(exposed_before_edit, VoxelFace::positive_x) == 15
                        && face_coverage(hidden_after_edit, VoxelFace::positive_x) == 0,
                    "An edit must rebuild filtered border coverage in the neighbouring page");

    const FilteredPage deterministic_first = builder.filtered_page(
        {.lod = 2, .x = 0, .y = 0, .z = 0});
    builder.clear_cache();
    const FilteredPage deterministic_second = builder.filtered_page(
        {.lod = 2, .x = 0, .y = 0, .z = 0});
    valid &= expect(deterministic_first.cells == deterministic_second.cells,
                    "Mip output must be deterministic after rebuilding");

    const VoxelCoordinate negative_edit{-1, 0, -17};
    const EditInvalidation invalidation = builder.edit(negative_edit, Voxel::solid);
    valid &= expect(std::ranges::find(
                        invalidation.pages,
                        PageKey{.lod = 0, .x = -1, .y = 0, .z = -2})
                        != invalidation.pages.end()
                        && std::ranges::find(
                               invalidation.pages,
                               PageKey{.lod = 1, .x = -1, .y = 0, .z = -1})
                            != invalidation.pages.end(),
                    "Ancestor invalidation must use floor division for negative coordinates");
    valid &= expect(std::ranges::find(
                        invalidation.pages,
                        PageKey{.lod = 0, .x = -1, .y = -1, .z = -2})
                        != invalidation.pages.end(),
                    "An edit must invalidate a neighbouring page whose border contribution changed");
    const EditInvalidation repeated = builder.edit(negative_edit, Voxel::solid);
    valid &= expect(repeated.pages.empty()
                        && repeated.world_revision == invalidation.world_revision,
                    "Retrying an applied edit must not create new invalidation work");

    const PageKey parent_key{.lod = 1, .x = 0, .y = 0, .z = 0};
    const PageKey child_key{.lod = 0, .x = 0, .y = 0, .z = 0};
    const FilteredPage old_child = builder.filtered_page(child_key);
    static_cast<void>(builder.edit({0, 0, 0}, Voxel::solid));
    const FilteredPage new_parent = builder.filtered_page(parent_key);
    valid &= expect(!page_revisions_are_compatible(new_parent, old_child, 0),
                    "A rebuilt parent must reject a stale child revision");
    const FilteredPage new_child = builder.filtered_page(child_key);
    valid &= expect(page_revisions_are_compatible(new_parent, new_child, 0),
                    "A parent and rebuilt child must publish as one compatible revision view");

    return valid ? 0 : 1;
}
