#include "residency.hpp"

#include <algorithm>
#include <limits>
#include <set>
#include <stdexcept>
#include <tuple>

namespace jord {
namespace {

std::int64_t floor_divide_by_two(std::int64_t value)
{
    const std::int64_t quotient = value / 2;
    return quotient - static_cast<std::int64_t>(value % 2 < 0);
}

}

ResidencyCache::ResidencyCache(ResidencyConfig config)
    : config_(config)
{
    if (config_.physical_page_capacity == 0 || config_.feedback_capacity == 0
        || config_.bytes_per_page == 0) {
        throw std::invalid_argument("Residency capacities and page size must be non-zero");
    }
    if (config_.physical_page_capacity
        > std::numeric_limits<std::size_t>::max() / config_.bytes_per_page) {
        throw std::overflow_error("The physical page-pool byte budget overflows size_t");
    }
}

std::size_t ResidencyCache::pool_byte_budget() const
{
    return config_.physical_page_capacity * config_.bytes_per_page;
}

std::size_t ResidencyCache::resident_count() const
{
    return resident_.size();
}

std::size_t ResidencyCache::feedback_count() const
{
    return feedback_.size();
}

bool ResidencyCache::contains(PageKey key) const
{
    return resident_.contains(key);
}

std::optional<std::size_t> ResidencyCache::physical_slot(PageKey key) const
{
    const auto page = resident_.find(key);
    return page == resident_.end() ? std::nullopt
                                   : std::optional<std::size_t>{page->second.physical_slot};
}

PageKey ResidencyCache::parent_key(PageKey child)
{
    return {
        .lod = child.lod + 1,
        .x = floor_divide_by_two(child.x),
        .y = floor_divide_by_two(child.y),
        .z = floor_divide_by_two(child.z),
    };
}

std::optional<PageKey> ResidencyCache::best_resident_ancestor(PageKey desired) const
{
    PageKey candidate = desired;
    while (candidate.lod <= maximum_lod) {
        if (contains(candidate)) {
            return candidate;
        }
        if (candidate.lod == maximum_lod) {
            break;
        }
        candidate = parent_key(candidate);
    }
    return std::nullopt;
}

void ResidencyCache::begin_frame(std::uint64_t frame)
{
    current_frame_ = std::max(current_frame_, frame);
}

void ResidencyCache::mark_used(PageKey key)
{
    const auto page = resident_.find(key);
    if (page != resident_.end()) {
        page->second.last_used_frame = current_frame_;
    }
}

double ResidencyCache::feedback_priority(const RefinementFeedback& feedback)
{
    return static_cast<double>(std::max(feedback.visible_pixel_estimate, 0.0F))
            * (1.0 + static_cast<double>(std::max(feedback.motion_alignment, 0.0F)))
        + static_cast<double>(std::max(feedback.projected_error_pixels, 0.0F)) * 8.0;
}

void ResidencyCache::submit_feedback(RefinementFeedback feedback)
{
    const auto existing = feedback_.find(feedback.key);
    if (existing != feedback_.end()) {
        existing->second.projected_error_pixels = std::max(
            existing->second.projected_error_pixels, feedback.projected_error_pixels);
        existing->second.visible_pixel_estimate = std::max(
            existing->second.visible_pixel_estimate, feedback.visible_pixel_estimate);
        existing->second.motion_alignment = std::max(
            existing->second.motion_alignment, feedback.motion_alignment);
        return;
    }
    if (feedback_.size() < config_.feedback_capacity) {
        feedback_.emplace(feedback.key, feedback);
        return;
    }

    const auto lowest = std::ranges::min_element(
        feedback_,
        {},
        [](const auto& item) { return feedback_priority(item.second); });
    if (lowest != feedback_.end()
        && feedback_priority(feedback) > feedback_priority(lowest->second)) {
        feedback_.erase(lowest);
        feedback_.emplace(feedback.key, feedback);
    }
}

std::vector<RefinementFeedback> ResidencyCache::take_generation_jobs(std::size_t maximum_jobs)
{
    std::vector<RefinementFeedback> ordered;
    ordered.reserve(feedback_.size());
    for (const auto& [key, feedback] : feedback_) {
        static_cast<void>(key);
        ordered.push_back(feedback);
    }
    std::ranges::sort(ordered, [](const RefinementFeedback& left,
                                  const RefinementFeedback& right) {
        const double left_priority = feedback_priority(left);
        const double right_priority = feedback_priority(right);
        return left_priority == right_priority ? left.key < right.key
                                               : left_priority > right_priority;
    });
    if (ordered.size() > maximum_jobs) {
        ordered.resize(maximum_jobs);
    }
    for (const RefinementFeedback& job : ordered) {
        feedback_.erase(job.key);
    }
    return ordered;
}

bool ResidencyCache::revisions_are_consistent(const std::map<PageKey, ResidentPage>& pages)
{
    for (const auto& [key, page] : pages) {
        if (!page.description.parent.parent.has_value()) {
            continue;
        }
        const auto parent = pages.find(*page.description.parent.parent);
        if (parent == pages.end()) {
            return false;
        }
        const std::size_t ordinal = page.description.parent.child_ordinal;
        if (ordinal >= parent->second.description.child_revisions.size()
            || parent->second.description.key.lod == 0) {
            return false;
        }
        const auto expected_keys = child_page_keys(parent->second.description.key);
        if (expected_keys[ordinal] != key
            || parent->second.description.child_revisions[ordinal]
                != page.description.revision) {
            return false;
        }
    }
    return true;
}

bool ResidencyCache::publish(std::span<const ResidentPageDescription> pages)
{
    if (pages.empty()) {
        return true;
    }

    std::map<PageKey, ResidentPage> proposed = resident_;
    std::set<PageKey> protected_pages;
    for (const ResidentPageDescription& description : pages) {
        protected_pages.insert(description.key);
        const auto existing = proposed.find(description.key);
        if (existing == proposed.end()) {
            proposed.emplace(description.key,
                             ResidentPage{
                                 .description = description,
                                 .physical_slot = config_.physical_page_capacity,
                                 .last_used_frame = current_frame_,
                             });
        } else {
            existing->second.description = description;
            existing->second.last_used_frame = current_frame_;
        }
    }

    std::map<PageKey, std::size_t> resident_child_counts;
    for (const auto& [key, page] : proposed) {
        static_cast<void>(page);
        resident_child_counts.emplace(key, 0);
    }
    for (const auto& [key, page] : proposed) {
        static_cast<void>(key);
        if (!page.description.parent.parent.has_value()) {
            continue;
        }
        const auto parent = resident_child_counts.find(*page.description.parent.parent);
        if (parent != resident_child_counts.end()) {
            ++parent->second;
        }
    }

    using EvictionRank = std::tuple<bool, std::uint32_t, std::uint64_t, PageKey>;
    std::set<EvictionRank> evictable_leaves;
    const auto add_evictable_leaf = [&](PageKey key) {
        const auto page = proposed.find(key);
        const auto child_count = resident_child_counts.find(key);
        if (page == proposed.end() || child_count == resident_child_counts.end()
            || child_count->second != 0 || protected_pages.contains(key)) {
            return;
        }
        evictable_leaves.emplace(
            !page->second.description.parent.parent.has_value(),
            key.lod,
            page->second.last_used_frame,
            key);
    };
    for (const auto& [key, page] : proposed) {
        static_cast<void>(page);
        add_evictable_leaf(key);
    }

    while (proposed.size() > config_.physical_page_capacity) {
        if (evictable_leaves.empty()) {
            return false;
        }
        const PageKey eviction_key = std::get<3>(*evictable_leaves.begin());
        evictable_leaves.erase(evictable_leaves.begin());
        const auto eviction = proposed.find(eviction_key);
        if (eviction == proposed.end()) {
            return false;
        }
        const std::optional<PageKey> parent_key = eviction->second.description.parent.parent;
        proposed.erase(eviction);
        resident_child_counts.erase(eviction_key);

        if (parent_key.has_value()) {
            const auto parent_child_count = resident_child_counts.find(*parent_key);
            if (parent_child_count != resident_child_counts.end()
                && parent_child_count->second > 0) {
                --parent_child_count->second;
                if (parent_child_count->second == 0) {
                    add_evictable_leaf(*parent_key);
                }
            }
        }
    }

    if (!revisions_are_consistent(proposed)) {
        return false;
    }

    std::vector<bool> used_slots(config_.physical_page_capacity, false);
    for (auto& [key, page] : proposed) {
        const auto existing = resident_.find(key);
        if (existing != resident_.end()) {
            page.physical_slot = existing->second.physical_slot;
            used_slots[page.physical_slot] = true;
        }
    }
    std::size_t next_slot = 0;
    for (auto& [key, page] : proposed) {
        static_cast<void>(key);
        if (page.physical_slot < config_.physical_page_capacity) {
            continue;
        }
        while (next_slot < used_slots.size() && used_slots[next_slot]) {
            ++next_slot;
        }
        if (next_slot == used_slots.size()) {
            return false;
        }
        page.physical_slot = next_slot;
        used_slots[next_slot] = true;
    }

    resident_ = std::move(proposed);
    return true;
}

bool ResidencyCache::publish(std::initializer_list<ResidentPageDescription> pages)
{
    return publish(std::span<const ResidentPageDescription>{pages.begin(), pages.size()});
}

std::vector<PageTableEntry> ResidencyCache::page_table() const
{
    std::vector<PageTableEntry> table;
    table.reserve(resident_.size());
    for (const auto& [key, page] : resident_) {
        PageTableEntry entry{
            .key = key,
            .revision = page.description.revision,
            .physical_slot = page.physical_slot,
            .parent_slot = {},
            .child_slots = {},
        };
        if (page.description.parent.parent.has_value()) {
            entry.parent_slot = physical_slot(*page.description.parent.parent);
        }
        if (key.lod > 0) {
            const auto children = child_page_keys(key);
            for (std::size_t ordinal = 0; ordinal < children.size(); ++ordinal) {
                const auto child = resident_.find(children[ordinal]);
                if (child != resident_.end()
                    && child->second.description.parent.parent == key
                    && page.description.child_revisions[ordinal]
                        == child->second.description.revision) {
                    entry.child_slots[ordinal] = child->second.physical_slot;
                }
            }
        }
        table.push_back(entry);
    }
    return table;
}

bool ResidencyCache::page_table_is_revision_consistent() const
{
    return revisions_are_consistent(resident_);
}

}
