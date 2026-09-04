#include "lod_policy.hpp"

#include "voxel_hierarchy.hpp"
#include "world_coordinates.hpp"

#include <algorithm>
#include <cmath>
#include <numbers>
#include <stdexcept>

namespace jord {
namespace {

#define JORD_LOD_SCALAR double
#define JORD_LOD_UINT std::uint32_t
#define JORD_LOD_MAX std::max
#define JORD_LOD_MIN std::min
#define JORD_LOD_CLAMP std::clamp
#define JORD_LOD_TAN std::tan
#define JORD_LOD_LOG2 std::log2
#define JORD_LOD_FLOOR std::floor
#define JORD_LOD_ABS std::abs
#define JORD_LOD_RADIANS(value) ((value) * std::numbers::pi_v<double> / 180.0)
#define JORD_LOD_TO_UINT(value) static_cast<std::uint32_t>(value)
#define JORD_LOD_FROM_UINT(value) static_cast<double>(value)
#include "lod_policy_shared.inc"
#undef JORD_LOD_FROM_UINT
#undef JORD_LOD_TO_UINT
#undef JORD_LOD_RADIANS
#undef JORD_LOD_ABS
#undef JORD_LOD_FLOOR
#undef JORD_LOD_LOG2
#undef JORD_LOD_TAN
#undef JORD_LOD_CLAMP
#undef JORD_LOD_MIN
#undef JORD_LOD_MAX
#undef JORD_LOD_UINT
#undef JORD_LOD_SCALAR

}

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
    return jord_shared_pixel_footprint(
        ray_distance,
        vertical_fov_degrees,
        static_cast<double>(framebuffer_height),
        WorldCoordinateSystem::default_voxel_edge_length);
}

double continuous_lod(double footprint, double voxel_edge_length)
{
    if (!std::isfinite(footprint) || footprint < 0.0
        || !std::isfinite(voxel_edge_length) || voxel_edge_length <= 0.0) {
        throw std::invalid_argument("Continuous-LOD inputs are outside their valid range");
    }
    return jord_shared_continuous_lod(footprint, voxel_edge_length, maximum_lod);
}

double level_blend(double continuous_level)
{
    if (!std::isfinite(continuous_level)) {
        throw std::invalid_argument("Continuous LOD must be finite");
    }
    return jord_shared_level_blend(continuous_level);
}

std::uint32_t finer_lod(double continuous_level)
{
    if (!std::isfinite(continuous_level)
        || continuous_level < 0.0
        || continuous_level > static_cast<double>(maximum_lod)) {
        throw std::invalid_argument("Continuous LOD is outside Jord's supported range");
    }
    return jord_shared_finer_lod(continuous_level);
}

std::uint32_t coarser_lod(double continuous_level)
{
    if (!std::isfinite(continuous_level)
        || continuous_level < 0.0
        || continuous_level > static_cast<double>(maximum_lod)) {
        throw std::invalid_argument("Continuous LOD is outside Jord's supported range");
    }
    return jord_shared_coarser_lod(continuous_level, maximum_lod);
}

bool surface_intervals_overlap(double first_distance,
                               double first_error,
                               double second_distance,
                               double second_error)
{
    if (!std::isfinite(first_distance) || !std::isfinite(first_error)
        || !std::isfinite(second_distance) || !std::isfinite(second_error)) {
        throw std::invalid_argument("Surface intervals must be finite");
    }
    return jord_shared_surface_intervals_overlap(
        first_distance, first_error, second_distance, second_error);
}

LodDecision LodPolicy::choose(LodSelectionInput input) const
{
    const double footprint = pixel_footprint(input.ray_distance,
                                             input.vertical_fov_degrees,
                                             input.framebuffer_height);
    const double continuous_level = continuous_lod(
        footprint, WorldCoordinateSystem::default_voxel_edge_length);
    const std::uint32_t finer_level = finer_lod(continuous_level);
    const std::uint32_t coarser_level = coarser_lod(continuous_level);
    const double total_error = std::max(input.geometric_error, 0.0)
        + std::max(input.curvature_error, 0.0);
    const double projected_error = total_error / footprint;
    const double threshold = input.has_resident_child
        ? lod_resident_child_error_pixels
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
