#include "lod_policy.hpp"

#include "voxel_hierarchy.hpp"
#include "world_coordinates.hpp"

#include <algorithm>
#include <cmath>
#include <numbers>
#include <stdexcept>

namespace jord {

double pixel_footprint(double ray_distance,
                       double vertical_fov_degrees,
                       std::uint32_t framebuffer_height)
{
    if (!std::isfinite(ray_distance) || ray_distance < 0.0
        || !std::isfinite(vertical_fov_degrees)
        || vertical_fov_degrees <= 0.0 || vertical_fov_degrees >= 180.0
        || framebuffer_height == 0) {
        throw std::invalid_argument("Pixel-footprint inputs are outside their valid range");
    }
    const double half_fov_radians = vertical_fov_degrees
        * std::numbers::pi_v<double> / 360.0;
    return 2.0 * ray_distance * std::tan(half_fov_radians)
        / static_cast<double>(framebuffer_height);
}

double continuous_lod(double footprint, double voxel_edge_length)
{
    if (!std::isfinite(footprint) || footprint < 0.0
        || !std::isfinite(voxel_edge_length) || voxel_edge_length <= 0.0) {
        throw std::invalid_argument("Continuous-LOD inputs are outside their valid range");
    }
    return std::clamp(std::log2(std::max(footprint, voxel_edge_length)
                                / voxel_edge_length),
                      0.0,
                      static_cast<double>(maximum_lod));
}

double level_blend(double continuous_level)
{
    if (!std::isfinite(continuous_level)) {
        throw std::invalid_argument("Continuous LOD must be finite");
    }
    return continuous_level - std::floor(continuous_level);
}

LodDecision LodPolicy::choose(LodSelectionInput input) const
{
    const double footprint = std::max(
        pixel_footprint(input.ray_distance,
                        input.vertical_fov_degrees,
                        input.framebuffer_height),
        WorldCoordinateSystem::default_voxel_edge_length);
    const double continuous_level = continuous_lod(
        footprint, WorldCoordinateSystem::default_voxel_edge_length);
    const std::uint32_t finer_level = static_cast<std::uint32_t>(
        std::floor(continuous_level));
    const std::uint32_t coarser_level = std::min(finer_level + 1, maximum_lod);
    const double total_error = std::max(input.geometric_error, 0.0)
        + std::max(input.curvature_error, 0.0);
    const double projected_error = total_error / footprint;
    const double threshold = input.refinement_was_requested
        ? retained_request_error_pixels
        : maximum_error_pixels;
    const bool force_error = projected_error > threshold;
    const bool force_appearance = input.appearance_variation
        || input.emissive_importance > 0.0;
    const bool footprint_requires_finer = input.node_lod > coarser_level;
    const bool refine = input.node_lod > 0
        && (footprint_requires_finer || force_error || force_appearance);
    return {
        .continuous_level = continuous_level,
        .finer_level = finer_level,
        .coarser_level = coarser_level,
        .blend = level_blend(continuous_level),
        .projected_error_pixels = projected_error,
        .refinement_threshold_pixels = threshold,
        .force_finer_for_error = force_error,
        .force_finer_for_appearance = force_appearance,
        .refine = refine,
        .render_resident_parent = refine && !input.child_resident,
    };
}

}
