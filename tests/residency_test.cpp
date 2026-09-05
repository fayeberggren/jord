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
        .request_capacity = 2,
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

    cache.begin_frame({.voxel_x = 0.0, .voxel_z = 0.0});
    cache.submit_request(fine);
    cache.submit_request(fine);
    cache.submit_request({.lod = 0, .x = 2, .y = 0, .z = 0});
    cache.submit_request({.lod = 0, .x = 3, .y = 0, .z = 0});
    valid &= expect(cache.request_count() == 2,
                    "The request queue must deduplicate page keys and stay bounded");
    const auto jobs = cache.take_generation_jobs(2);
    valid &= expect(jobs.size() == 2 && jobs[0] == fine && jobs[1].x == 2,
                    "The bounded request queue must retain the nearest pages");

    ResidencyCache radial_requests({
        .physical_page_capacity = 4,
        .request_capacity = 4,
        .bytes_per_page = 1,
    });
    radial_requests.begin_frame({.voxel_x = 0.0, .voxel_z = 0.0});
    radial_requests.submit_request({.lod = 0, .x = 100, .y = 0, .z = 0});
    radial_requests.submit_request({.lod = 0, .x = 2, .y = 0, .z = 0});
    const auto radial_jobs = radial_requests.take_generation_jobs(2);
    valid &= expect(radial_jobs.size() == 2 && radial_jobs[0].x == 2,
                    "Generation must expand by horizontal distance from the player");

    ResidencyCache batched_requests({8, 8, 1});
    batched_requests.begin_frame({0, 0});
    for (int x = 1; x <= 6; ++x) {
        batched_requests.submit_request({0, x, 0, 0});
    }
    const auto first_batch = batched_requests.take_generation_jobs(2);
    batched_requests.submit_request({0, 0, 0, 0});
    const auto next_batch = batched_requests.take_generation_jobs(2);
    const auto last_batch = batched_requests.take_generation_jobs(8);
    valid &= expect(first_batch[0].x == 1 && first_batch[1].x == 2
                        && next_batch[0].x == 0 && next_batch[1].x == 3
                        && last_batch.size() == 3 && last_batch[0].x == 4
                        && batched_requests.request_count() == 0,
                    "Batch selection must preserve distance order after new requests arrive");

    ResidencyCache revisions({
        .physical_page_capacity = 4,
        .request_capacity = 4,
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

    ResidencyCache radial_admission({
        .physical_page_capacity = 3,
        .request_capacity = 8,
        .bytes_per_page = 1,
    });
    radial_admission.begin_frame({.voxel_x = 0.0, .voxel_z = 0.0});
    const PageKey admission_root{.lod = 3, .x = 0, .y = 0, .z = 0};
    const auto admission_children = child_page_keys(admission_root);
    std::array<std::uint64_t, 8> admission_revisions{};
    admission_revisions.fill(1);
    valid &= expect(radial_admission.publish({
                        description(admission_root, 1, admission_revisions),
                        description(admission_children[0],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 0}),
                        description(admission_children[1],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 1}),
                    }),
                    "The radial admission fixture must fill with related pages");
    const std::array far_request{
        description(admission_children[5],
                    1,
                    {},
                    {.parent = admission_root, .child_ordinal = 5}),
    };
    valid &= expect(radial_admission.admit(far_request).empty()
                        && !radial_admission.contains(admission_children[5]),
                    "A farther page must not displace a nearer resident page");

    ResidencyCache stable_radial_boundary({
        .physical_page_capacity = 2,
        .request_capacity = 8,
        .bytes_per_page = 1,
    });
    stable_radial_boundary.begin_frame({.voxel_x = 0.0, .voxel_z = 0.0});
    valid &= expect(stable_radial_boundary.publish({
                        description(admission_root, 1, admission_revisions),
                        description(admission_children[0],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 0}),
                    }),
                    "The radial boundary fixture must fill to capacity");
    const std::array equal_distance_request{
        description(admission_children[2],
                    1,
                    {},
                    {.parent = admission_root, .child_ordinal = 2}),
    };
    valid &= expect(stable_radial_boundary.admit(equal_distance_request).empty()
                        && stable_radial_boundary.contains(admission_children[0]),
                    "Equal-distance admission must converge on a stable page set");

    ResidencyCache stable_missing_admission({
        .physical_page_capacity = 3,
        .request_capacity = 8,
        .bytes_per_page = 1,
    });
    stable_missing_admission.begin_frame({.voxel_x = 0.0, .voxel_z = 0.0});
    valid &= expect(stable_missing_admission.publish({
                        description(admission_root, 1, admission_revisions),
                        description(admission_children[0],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 0}),
                        description(admission_children[1],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 1}),
                    }),
                    "The stable missing-page fixture must fill to capacity");
    stable_missing_admission.touch(admission_children[5]);
    const auto missing_request = stable_missing_admission.admit(far_request);
    valid &= expect(missing_request.empty()
                        && !stable_missing_admission.contains(admission_children[5])
                        && stable_missing_admission.contains(admission_children[0]),
                    "Touching a missing page must not let it displace a nearer resident leaf");

    radial_admission.begin_frame({.voxel_x = 128.0, .voxel_z = 128.0});
    const auto moved_admission = radial_admission.admit(far_request);
    valid &= expect(moved_admission.size() == 1
                        && radial_admission.contains(admission_children[5])
                        && !radial_admission.contains(admission_children[0]),
                    "Moving the player must admit nearby pages and evict the farthest leaf");

    ResidencyCache saturated_near_admission({
        .physical_page_capacity = 3,
        .request_capacity = 8,
        .bytes_per_page = 1,
    });
    saturated_near_admission.begin_frame({.voxel_x = 128.0, .voxel_z = 128.0});
    valid &= expect(saturated_near_admission.publish({
                        description(admission_root, 1, admission_revisions),
                        description(admission_children[0],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 0}),
                        description(admission_children[1],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 1}),
                    }),
                    "The near-admission fixture must fill to capacity");
    saturated_near_admission.touch(admission_children[0]);
    saturated_near_admission.touch(admission_children[1]);
    saturated_near_admission.touch(admission_children[5]);
    const auto nearer_request = saturated_near_admission.admit(far_request);
    valid &= expect(nearer_request.size() == 1
                        && saturated_near_admission.contains(admission_children[5])
                        && !saturated_near_admission.contains(admission_children[0]),
                    "A nearer missing page must displace a recently used farther leaf");

    ResidencyCache equal_distance_refinement({
        .physical_page_capacity = 3,
        .request_capacity = 8,
        .bytes_per_page = 1,
    });
    equal_distance_refinement.begin_frame({.voxel_x = 64.0, .voxel_z = 0.0});
    std::array<std::uint64_t, 8> grandchild_revisions{};
    grandchild_revisions.fill(1);
    valid &= expect(equal_distance_refinement.publish({
                        description(admission_root, 1, admission_revisions),
                        description(admission_children[0],
                                    1,
                                    grandchild_revisions,
                                    {.parent = admission_root, .child_ordinal = 0}),
                        description(admission_children[1],
                                    1,
                                    {},
                                    {.parent = admission_root, .child_ordinal = 1}),
                    }),
                    "The equal-distance refinement fixture must fill to capacity");
    equal_distance_refinement.touch(admission_children[0]);
    equal_distance_refinement.touch(admission_children[1]);
    const PageKey nearer_grandchild = child_page_keys(admission_children[0])[1];
    const std::array grandchild_request{
        description(nearer_grandchild,
                    1,
                    {},
                    {.parent = admission_children[0], .child_ordinal = 1}),
    };
    const auto refined_request = equal_distance_refinement.admit(grandchild_request);
    valid &= expect(refined_request.size() == 1
                        && equal_distance_refinement.contains(nearer_grandchild)
                        && !equal_distance_refinement.contains(admission_children[1]),
                    "A finer requested page must displace an equally near coarse leaf");

    constexpr std::size_t production_capacity = 3'807;
    constexpr std::size_t production_replacement_batch = 59;
    ResidencyCache saturated({
        .physical_page_capacity = production_capacity,
        .request_capacity = 8'192,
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

    ResidencyCache mutation_cache({96, 96, 1});
    std::array<std::uint64_t, 8> expected_revisions{};
    expected_revisions.fill(1);
    std::vector<ResidentPageDescription> catalogue{
        description({3, 0, 0, 0}, 1, expected_revisions)};
    for (std::size_t index = 0; index < catalogue.size(); ++index) {
        const PageKey parent = catalogue[index].key;
        if (parent.lod == 0) continue;
        const auto children = child_page_keys(parent);
        for (std::uint8_t ordinal = 0; ordinal < 8; ++ordinal) {
            catalogue.push_back(description(children[ordinal], 1, expected_revisions,
                {.parent = parent, .child_ordinal = ordinal}));
        }
    }
    valid &= expect(mutation_cache.publish(std::span(catalogue).first(73)),
                    "The mutation fixture must publish its connected internal tree");
    std::uint32_t random = 0x4923a71U;
    for (std::size_t iteration = 0; iteration < 512; ++iteration) {
        random = random * 1664525U + 1013904223U;
        mutation_cache.begin_frame({double(random & 127U), double((random >> 8U) & 127U)});
        auto candidate = catalogue[random % catalogue.size()];
        if ((random & 8U) != 0) {
            candidate.revision = 2;
            candidate.child_revisions.fill(2);
        }
        if ((random & 1U) != 0) {
            static_cast<void>(mutation_cache.publish({candidate}));
        } else {
            static_cast<void>(mutation_cache.admit(std::span(&candidate, 1)));
        }
        valid &= expect(mutation_cache.page_table_is_revision_consistent()
                            && mutation_cache.resident_count() <= 96,
                        "Incremental validation must preserve every parent link through mixed updates and evictions");
    }

    return valid ? 0 : 1;
}
