#pragma once

#include "voxel_hierarchy.hpp"

#include <array>
#include <cstddef>
#include <cstdint>
#include <initializer_list>
#include <map>
#include <optional>
#include <set>
#include <span>
#include <vector>

namespace jord {

struct ResidencyConfig {
    std::size_t physical_page_capacity;
    std::size_t request_capacity;
    std::size_t bytes_per_page;
};

struct ResidencyFocus {
    double voxel_x;
    double voxel_z;
};

struct ParentLink {
    std::optional<PageKey> parent;
    std::uint8_t child_ordinal{};

    bool operator==(const ParentLink&) const = default;
};

struct ResidentPageDescription {
    PageKey key;
    std::uint64_t revision;
    std::array<std::uint64_t, 8> child_revisions{};
    ParentLink parent;

    bool operator==(const ResidentPageDescription&) const = default;
};

struct PageTableEntry {
    PageKey key;
    std::uint64_t revision;
    std::size_t physical_slot;
    std::optional<std::size_t> parent_slot;
    std::array<std::optional<std::size_t>, 8> child_slots;
};

class ResidencyCache {
public:
    explicit ResidencyCache(ResidencyConfig config);

    [[nodiscard]] std::size_t pool_byte_budget() const;
    [[nodiscard]] std::size_t resident_count() const;
    [[nodiscard]] std::size_t request_count() const;
    [[nodiscard]] bool contains(PageKey key) const;
    [[nodiscard]] std::optional<std::size_t> physical_slot(PageKey key) const;
    [[nodiscard]] std::optional<PageKey> best_resident_ancestor(PageKey desired) const;
    [[nodiscard]] std::vector<PageTableEntry> page_table() const;
    [[nodiscard]] bool page_table_is_revision_consistent() const;

    void begin_frame(ResidencyFocus focus);
    void touch(PageKey key);
    void submit_request(PageKey key);
    [[nodiscard]] std::vector<PageKey> take_generation_jobs(
        std::size_t maximum_jobs);

    bool publish(std::span<const ResidentPageDescription> pages);
    bool publish(std::initializer_list<ResidentPageDescription> pages);
    [[nodiscard]] std::vector<PageKey> admit(
        std::span<const ResidentPageDescription> pages);

private:
    struct ResidentPage {
        ResidentPageDescription description;
        std::size_t physical_slot;
    };

    ResidencyConfig config_;
    ResidencyFocus focus_{};
    std::map<PageKey, ResidentPage> resident_;
    std::set<PageKey> requests_;
    std::vector<PageKey> ordered_requests_;
    std::size_t next_request_{};
    std::map<PageKey, std::uint64_t> last_touched_frame_;
    std::uint64_t frame_index_{};

    [[nodiscard]] double horizontal_distance_squared(PageKey key) const;
    [[nodiscard]] bool request_precedes(PageKey left, PageKey right) const;
    [[nodiscard]] static PageKey parent_key(PageKey child);
    [[nodiscard]] static bool page_is_revision_consistent(
        const ResidentPage& page, const std::map<PageKey, ResidentPage>& pages);
    [[nodiscard]] static bool revisions_are_consistent(
        const std::map<PageKey, ResidentPage>& pages);
    bool update_residency(std::span<const ResidentPageDescription> pages,
                          bool require_all,
                          std::vector<PageKey>* admitted);
};

}
