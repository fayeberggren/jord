#pragma once

#include "voxel_hierarchy.hpp"

#include <array>
#include <cstddef>
#include <cstdint>
#include <initializer_list>
#include <map>
#include <optional>
#include <span>
#include <vector>

namespace jord {

struct ResidencyConfig {
    std::size_t physical_page_capacity;
    std::size_t feedback_capacity;
    std::size_t bytes_per_page;
};

struct ParentLink {
    std::optional<PageKey> parent;
    std::uint8_t child_ordinal{};
};

struct ResidentPageDescription {
    PageKey key;
    std::uint64_t revision;
    std::array<std::uint64_t, 8> child_revisions{};
    ParentLink parent;
};

struct RefinementFeedback {
    PageKey key;
    float projected_error_pixels;
    float visible_pixel_estimate;
    float motion_alignment;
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
    [[nodiscard]] std::size_t feedback_count() const;
    [[nodiscard]] bool contains(PageKey key) const;
    [[nodiscard]] std::optional<std::size_t> physical_slot(PageKey key) const;
    [[nodiscard]] std::optional<PageKey> best_resident_ancestor(PageKey desired) const;
    [[nodiscard]] std::vector<PageTableEntry> page_table() const;
    [[nodiscard]] bool page_table_is_revision_consistent() const;

    void begin_frame(std::uint64_t frame);
    void mark_used(PageKey key);
    void submit_feedback(RefinementFeedback feedback);
    [[nodiscard]] std::vector<RefinementFeedback> take_generation_jobs(
        std::size_t maximum_jobs);

    bool publish(std::span<const ResidentPageDescription> pages);
    bool publish(std::initializer_list<ResidentPageDescription> pages);

private:
    struct ResidentPage {
        ResidentPageDescription description;
        std::size_t physical_slot;
        std::uint64_t last_used_frame;
    };

    ResidencyConfig config_;
    std::uint64_t current_frame_{};
    std::map<PageKey, ResidentPage> resident_;
    std::map<PageKey, RefinementFeedback> feedback_;

    [[nodiscard]] static double feedback_priority(const RefinementFeedback& feedback);
    [[nodiscard]] static PageKey parent_key(PageKey child);
    [[nodiscard]] static bool revisions_are_consistent(
        const std::map<PageKey, ResidentPage>& pages);
};

}
