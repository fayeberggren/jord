#include "residency.hpp"

#include <algorithm>
#include <cmath>
#include <limits>
#include <set>
#include <stdexcept>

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
    if (config_.physical_page_capacity == 0 || config_.request_capacity == 0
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

std::size_t ResidencyCache::request_count() const
{
    return requests_.size();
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

void ResidencyCache::begin_frame(ResidencyFocus focus)
{
    if (!std::isfinite(focus.voxel_x) || !std::isfinite(focus.voxel_z)) {
        throw std::invalid_argument("The residency focus must be finite");
    }
    focus_ = focus;
    requests_.clear();
    ordered_requests_.clear();
    next_request_ = 0;
    ++frame_index_;
    std::erase_if(last_touched_frame_, [this](const auto& touch) {
        return !resident_.contains(touch.first);
    });
}

void ResidencyCache::touch(PageKey key)
{
    if (resident_.contains(key)) {
        last_touched_frame_[key] = frame_index_;
    }
}

double ResidencyCache::horizontal_distance_squared(PageKey key) const
{
    const VoxelBounds bounds = page_bounds(key);
    const auto axis_distance = [](double focus, std::int64_t minimum, std::int64_t maximum) {
        if (focus < static_cast<double>(minimum)) {
            return static_cast<double>(minimum) - focus;
        }
        if (focus > static_cast<double>(maximum)) {
            return focus - static_cast<double>(maximum);
        }
        return 0.0;
    };
    const double x_distance = axis_distance(focus_.voxel_x, bounds.minimum.x, bounds.maximum.x);
    const double z_distance = axis_distance(focus_.voxel_z, bounds.minimum.z, bounds.maximum.z);
    return x_distance * x_distance + z_distance * z_distance;
}

bool ResidencyCache::request_precedes(PageKey left, PageKey right) const
{
    const double left_distance = horizontal_distance_squared(left);
    const double right_distance = horizontal_distance_squared(right);
    if (left_distance != right_distance) {
        return left_distance < right_distance;
    }
    if (left.lod != right.lod) {
        return left.lod < right.lod;
    }
    return left < right;
}

void ResidencyCache::submit_request(PageKey key)
{
    if (requests_.contains(key)) {
        return;
    }
    ordered_requests_.clear();
    next_request_ = 0;
    if (requests_.size() < config_.request_capacity) {
        requests_.insert(key);
        return;
    }

    const auto lowest_priority = std::ranges::max_element(
        requests_, [this](PageKey left, PageKey right) {
            return request_precedes(left, right);
        });
    if (lowest_priority != requests_.end() && request_precedes(key, *lowest_priority)) {
        requests_.erase(lowest_priority);
        requests_.insert(key);
    }
}

std::vector<PageKey> ResidencyCache::take_generation_jobs(std::size_t maximum_jobs)
{
    if (ordered_requests_.empty()) {
        struct RankedRequest {
            double distance;
            PageKey key;
        };
        std::vector<RankedRequest> ranked;
        ranked.reserve(requests_.size());
        for (const auto key : requests_) {
            ranked.push_back({horizontal_distance_squared(key), key});
        }
        std::ranges::sort(ranked, [](const auto& left, const auto& right) {
            return left.distance != right.distance
                ? left.distance < right.distance : left.key < right.key;
        });
        ordered_requests_.reserve(ranked.size());
        for (const auto& request : ranked) {
            ordered_requests_.push_back(request.key);
        }
        next_request_ = 0;
    }
    const auto count = std::min(maximum_jobs, ordered_requests_.size() - next_request_);
    const auto begin = ordered_requests_.begin() + next_request_;
    std::vector<PageKey> ordered(begin, begin + count);
    next_request_ += count;
    for (PageKey job : ordered) {
        requests_.erase(job);
    }
    return ordered;
}

bool ResidencyCache::page_is_revision_consistent(
    const ResidentPage& page, const std::map<PageKey, ResidentPage>& pages)
{
    if (!page.description.parent.parent.has_value()) {
        return true;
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
    return expected_keys[ordinal] == page.description.key
        && parent->second.description.child_revisions[ordinal] == page.description.revision;
}

bool ResidencyCache::revisions_are_consistent(const std::map<PageKey, ResidentPage>& pages)
{
    return std::ranges::all_of(pages, [&](const auto& entry) {
        return page_is_revision_consistent(entry.second, pages);
    });
}

bool ResidencyCache::update_residency(std::span<const ResidentPageDescription> pages,
                                      bool require_all,
                                      std::vector<PageKey>* admitted)
{
    if (pages.empty()) {
        return true;
    }
    const bool unchanged = std::ranges::all_of(pages, [this](const auto& description) {
        const auto existing = resident_.find(description.key);
        return existing != resident_.end() && existing->second.description == description;
    });
    if (unchanged) {
        if (admitted != nullptr) {
            for (const auto& description : pages) {
                admitted->push_back(description.key);
            }
        }
        return true;
    }

    std::map<PageKey, ResidentPage> proposed = resident_;
    std::set<PageKey> protected_pages;
    for (const ResidentPageDescription& description : pages) {
        if (require_all) {
            protected_pages.insert(description.key);
        }
        const auto existing = proposed.find(description.key);
        if (existing == proposed.end()) {
            proposed.emplace(description.key,
                             ResidentPage{
                                 .description = description,
                                 .physical_slot = config_.physical_page_capacity,
                             });
        } else {
            existing->second.description = description;
        }
    }

    if (proposed.size() > config_.physical_page_capacity) {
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

        struct EvictionRank {
            std::uint64_t last_touched_frame;
            bool root;
            double distance_squared;
            PageKey key;
        };
        const auto eviction_precedes = [](const EvictionRank& left,
                                           const EvictionRank& right) {
            if (left.root != right.root) {
                return !left.root;
            }
            if (left.distance_squared != right.distance_squared) {
                return left.distance_squared > right.distance_squared;
            }
            if (left.key.lod != right.key.lod) {
                return left.key.lod > right.key.lod;
            }
            if (left.last_touched_frame != right.last_touched_frame) {
                return left.last_touched_frame < right.last_touched_frame;
            }
            return left.key > right.key;
        };
        std::set<EvictionRank, decltype(eviction_precedes)> evictable_leaves(
            eviction_precedes);
        const auto add_evictable_leaf = [&](PageKey key) {
            const auto page = proposed.find(key);
            const auto child_count = resident_child_counts.find(key);
            if (page == proposed.end() || child_count == resident_child_counts.end()
                || child_count->second != 0 || protected_pages.contains(key)) {
                return;
            }
            const auto touch = last_touched_frame_.find(key);
            evictable_leaves.insert({
                .last_touched_frame = touch == last_touched_frame_.end()
                    ? 0U
                    : touch->second,
                .root = !page->second.description.parent.parent.has_value(),
                .distance_squared = horizontal_distance_squared(key),
                .key = key,
            });
        };
        for (const auto& [key, page] : proposed) {
            static_cast<void>(page);
            add_evictable_leaf(key);
        }

        while (proposed.size() > config_.physical_page_capacity) {
            if (evictable_leaves.empty()) {
                return false;
            }
            const PageKey eviction_key = evictable_leaves.begin()->key;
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
    }

    // Existing links were validated at publication. Only changed pages and their
    // immediate children can have acquired an incompatible parent revision.
    for (const auto& description : pages) {
        const auto changed = proposed.find(description.key);
        if (changed == proposed.end()) {
            continue;
        }
        if (!page_is_revision_consistent(changed->second, proposed)) {
            return false;
        }
        if (description.key.lod > 0) {
            for (const PageKey child_key : child_page_keys(description.key)) {
                const auto child = proposed.find(child_key);
                if (child != proposed.end() && !page_is_revision_consistent(child->second, proposed)) {
                    return false;
                }
            }
        }
    }

    std::vector<bool> used_slots(config_.physical_page_capacity, false);
    for (const auto& [key, page] : proposed) {
        static_cast<void>(key);
        if (page.physical_slot < config_.physical_page_capacity) {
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
    if (admitted != nullptr) {
        for (const ResidentPageDescription& description : pages) {
            if (resident_.contains(description.key)) {
                admitted->push_back(description.key);
            }
        }
    }
    return true;
}

bool ResidencyCache::publish(std::span<const ResidentPageDescription> pages)
{
    return update_residency(pages, true, nullptr);
}

bool ResidencyCache::publish(std::initializer_list<ResidentPageDescription> pages)
{
    return publish(std::span<const ResidentPageDescription>{pages.begin(), pages.size()});
}

std::vector<PageKey> ResidencyCache::admit(std::span<const ResidentPageDescription> pages)
{
    std::vector<PageKey> admitted;
    admitted.reserve(pages.size());
    if (!update_residency(pages, false, &admitted)) {
        admitted.clear();
    }
    return admitted;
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
