#pragma once

#include <cstdint>

namespace jord {

inline constexpr double lod_maximum_projected_error_pixels = 0.25;
inline constexpr double lod_resident_child_error_pixels = 0.20;

struct LodSelectionInput {
    std::uint32_t node_lod;
    double ray_distance;
    double vertical_fov_degrees;
    std::uint32_t framebuffer_height;
    double geometric_error;
    double curvature_error;
    bool appearance_variation;
    double emissive_importance;
    bool child_resident;
    bool has_resident_child;
};

struct LodDecision {
    double continuous_level;
    std::uint32_t finer_level;
    std::uint32_t coarser_level;
    double blend;
    double projected_error_pixels;
    double refinement_threshold_pixels;
    bool force_finer_for_error;
    bool force_finer_for_appearance;
    bool refine;
    bool render_resident_parent;
};

[[nodiscard]] double pixel_footprint(double ray_distance,
                                     double vertical_fov_degrees,
                                     std::uint32_t framebuffer_height);
[[nodiscard]] double continuous_lod(double pixel_footprint,
                                    double voxel_edge_length);
[[nodiscard]] std::uint32_t finer_lod(double continuous_level);
[[nodiscard]] std::uint32_t coarser_lod(double continuous_level);
[[nodiscard]] double level_blend(double continuous_level);
[[nodiscard]] bool surface_intervals_overlap(double first_distance,
                                             double first_error,
                                             double second_distance,
                                             double second_error);

class LodPolicy {
public:
    [[nodiscard]] constexpr double maximum_projected_error_pixels() const
    {
        return maximum_error_pixels;
    }

    [[nodiscard]] LodDecision choose(LodSelectionInput input) const;

private:
    static constexpr double maximum_error_pixels = lod_maximum_projected_error_pixels;
};

}
