#include "residency.hpp"

#include <array>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <iostream>
#include <string_view>
#include <vector>

namespace {

bool expect(bool condition, std::string_view message)
{
    if (!condition) {
        std::cerr << message << '\n';
    }
    return condition;
}

jord::ResidentPageDescription description(jord::PageKey key,
                                           std::uint64_t revision,
                                           std::array<std::uint64_t, 8> child_revisions = {},
                                           jord::ParentLink parent = {})
{
    return {
        .key = key,
        .revision = revision,
        .child_revisions = child_revisions,
        .parent = parent,
    };
}

}

int main()
{
    using namespace jord;

    bool valid = true;
    ResidencyCache cache({
        .physical_page_capacity = 3,
        .feedback_capacity = 2,
        .bytes_per_page = sizeof(FilteredCell) * render_brick_cell_count,
    });
    valid &= expect(cache.pool_byte_budget() == 3U * 65'536U,
                    "The physical page pool must expose its fixed byte budget");

    const PageKey root{.lod = 2, .x = 0, .y = 0, .z = 0};
    const PageKey child{.lod = 1, .x = 0, .y = 0, .z = 0};
    const PageKey fine{.lod = 0, .x = 0, .y = 0, .z = 0};
    std::array<std::uint64_t, 8> root_children{};
    root_children[0] = 1;
    std::array<std::uint64_t, 8> child_children{};
    child_children[0] = 1;
    valid &= expect(cache.publish({description(root, 1, root_children)}),
                    "A coarse root page must publish without descendants");
    valid &= expect(cache.publish({description(
                        child, 1, child_children, {.parent = root, .child_ordinal = 0})}),
                    "A compatible child page must publish under its resident parent");
    valid &= expect(cache.publish({description(
                        fine, 1, {}, {.parent = child, .child_ordinal = 0})}),
                    "A compatible fine page must publish under its resident parent");
    const std::size_t fine_slot = *cache.physical_slot(fine);
    valid &= expect(cache.publish({description(
                        fine, 1, {}, {.parent = child, .child_ordinal = 0})})
                        && cache.physical_slot(fine) == fine_slot
                        && cache.resident_count() == 3,
                    "Retrying the same publication must reuse its physical allocation");

    const PageKey sibling{.lod = 1, .x = 1, .y = 0, .z = 0};
    root_children[1] = 1;
    const std::array replacement_batch{
        description(root, 1, root_children),
        description(sibling, 1, {}, {.parent = root, .child_ordinal = 1}),
    };
    valid &= expect(cache.publish(replacement_batch),
                    "A sibling refinement must fit by evicting a finer leaf");
    valid &= expect(!cache.contains(fine) && cache.contains(child) && cache.contains(root),
                    "Memory pressure must evict fine leaves before usable parents");
    valid &= expect(cache.best_resident_ancestor(fine) == child,
                    "A missing fine page must fall back to its resident parent");

    cache.submit_feedback({
        .key = fine,
        .projected_error_pixels = 2.0F,
        .visible_pixel_estimate = 20.0F,
        .motion_alignment = 0.2F,
    });
    cache.submit_feedback({
        .key = fine,
        .projected_error_pixels = 4.0F,
        .visible_pixel_estimate = 40.0F,
        .motion_alignment = 0.8F,
    });
    cache.submit_feedback({
        .key = {.lod = 0, .x = 2, .y = 0, .z = 0},
        .projected_error_pixels = 1.0F,
        .visible_pixel_estimate = 4.0F,
        .motion_alignment = 0.0F,
    });
    cache.submit_feedback({
        .key = {.lod = 0, .x = 3, .y = 0, .z = 0},
        .projected_error_pixels = 8.0F,
        .visible_pixel_estimate = 80.0F,
        .motion_alignment = 1.0F,
    });
    valid &= expect(cache.feedback_count() == 2,
                    "The feedback queue must deduplicate requests and stay bounded");
    const auto jobs = cache.take_generation_jobs(2);
    valid &= expect(jobs.size() == 2 && jobs[0].key.x == 3 && jobs[1].key == fine
                        && jobs[1].projected_error_pixels == 4.0F,
                    "Generation jobs must prioritise visibility, error, and camera motion");

    ResidencyCache revisions({
        .physical_page_capacity = 4,
        .feedback_capacity = 4,
        .bytes_per_page = 1,
    });
    const PageKey revision_parent{.lod = 1, .x = -1, .y = 0, .z = 0};
    const PageKey revision_child{.lod = 0, .x = -2, .y = 0, .z = 0};
    std::array<std::uint64_t, 8> old_expected{};
    old_expected[0] = 1;
    valid &= expect(revisions.publish({description(revision_parent, 1, old_expected)}),
                    "The initial parent revision must publish");
    valid &= expect(revisions.publish({description(
                        revision_child,
                        1,
                        {},
                        {.parent = revision_parent, .child_ordinal = 0})}),
                    "The initial child revision must publish");

    std::array<std::uint64_t, 8> new_expected{};
    new_expected[0] = 3;
    valid &= expect(!revisions.publish({description(revision_parent, 3, new_expected)}),
                    "A new parent must not publish beside a stale resident child");
    const std::array revision_batch{
        description(revision_parent, 3, new_expected),
        description(revision_child,
                    3,
                    {},
                    {.parent = revision_parent, .child_ordinal = 0}),
    };
    valid &= expect(revisions.publish(revision_batch),
                    "Compatible parent and child revisions must publish atomically");
    valid &= expect(revisions.page_table_is_revision_consistent(),
                    "The visible page table must never contain stale parent-child pairs");

    const auto table = revisions.page_table();
    valid &= expect(table.size() == 2 && table[0].key == revision_child
                        && table[1].key == revision_parent,
                    "Page-table order must keep logical neighbours inspectable and stable");

    constexpr std::size_t production_capacity = 3'807;
    constexpr std::size_t production_replacement_batch = 59;
    ResidencyCache saturated({
        .physical_page_capacity = production_capacity,
        .feedback_capacity = 8'192,
        .bytes_per_page = 1,
    });
    std::vector<ResidentPageDescription> initial_pages;
    initial_pages.reserve(production_capacity);
    for (std::size_t index = 0; index < production_capacity; ++index) {
        initial_pages.push_back(description(
            {.lod = maximum_lod,
             .x = static_cast<std::int64_t>(index),
             .y = 0,
             .z = 0},
            1));
    }
    valid &= expect(saturated.publish(initial_pages),
                    "The production-sized residency cache must fill to capacity");

    std::vector<ResidentPageDescription> replacements;
    replacements.reserve(production_replacement_batch);
    for (std::size_t index = 0; index < production_replacement_batch; ++index) {
        replacements.push_back(description(
            {.lod = maximum_lod,
             .x = static_cast<std::int64_t>(production_capacity + index),
             .y = 0,
             .z = 0},
            1));
    }
    const auto replacement_start = std::chrono::steady_clock::now();
    valid &= expect(saturated.publish(replacements),
                    "A full cache must accept a production-sized replacement batch");
    const auto replacement_time = std::chrono::steady_clock::now() - replacement_start;
    valid &= expect(replacement_time < std::chrono::seconds(1),
                    "A full-cache replacement batch must not rescan the complete cache per page");

    return valid ? 0 : 1;
}
