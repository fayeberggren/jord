#include "lod_policy.hpp"

#include <cmath>
#include <iostream>
#include <string_view>

namespace {

bool expect(bool condition, std::string_view message)
{
    if (!condition) {
        std::cerr << message << '\n';
    }
    return condition;
}

bool near(double actual, double expected, double tolerance)
{
    return std::abs(actual - expected) <= tolerance;
}

}

int main()
{
    using namespace jord;

    bool valid = true;
    const LodPolicy policy;
    valid &= expect(near(policy.maximum_projected_error_pixels(), 0.25, 0.0),
                    "The initial perceptual geometric-error limit must be 0.25 pixels");

    const double footprint_720 = pixel_footprint(1'000.0, 85.0, 720);
    const double footprint_1440 = pixel_footprint(1'000.0, 85.0, 1'440);
    const double footprint_narrow = pixel_footprint(1'000.0, 50.0, 720);
    valid &= expect(near(footprint_720, footprint_1440 * 2.0, 1.0e-12),
                    "Doubling framebuffer height must halve a ray's pixel footprint");
    valid &= expect(footprint_narrow < footprint_720,
                    "A narrower field of view must request finer detail at equal distance");

    const double level = continuous_lod(footprint_720, 1.0 / 16.0);
    valid &= expect(level > 5.0 && level < 6.0,
                    "Continuous LOD must follow the ray footprint instead of distance rings");
    valid &= expect(near(level_blend(level), level - std::floor(level), 1.0e-12),
                    "Adjacent mip levels must use the fractional continuous-LOD blend");

    const LodDecision coarse_ok = policy.choose({
        .node_lod = 8,
        .ray_distance = 4'000.0,
        .vertical_fov_degrees = 85.0,
        .framebuffer_height = 720,
        .geometric_error = 0.1,
        .curvature_error = 0.1,
        .appearance_variation = false,
        .emissive_importance = 0.0,
        .child_resident = true,
        .refinement_was_requested = false,
    });
    valid &= expect(!coarse_ok.force_finer_for_error,
                    "A bounded coarse record below 0.25 pixels may remain resident");

    LodSelectionInput large_error{
        .node_lod = 8,
        .ray_distance = 4'000.0,
        .vertical_fov_degrees = 85.0,
        .framebuffer_height = 720,
        .geometric_error = 4.0,
        .curvature_error = 1.0,
        .appearance_variation = false,
        .emissive_importance = 0.0,
        .child_resident = false,
        .refinement_was_requested = false,
    };
    const LodDecision refine = policy.choose(large_error);
    valid &= expect(refine.refine && refine.render_resident_parent
                        && refine.force_finer_for_error,
                    "Missing fine data must request refinement while rendering its parent");

    large_error.appearance_variation = true;
    large_error.geometric_error = 0.0;
    large_error.curvature_error = 0.0;
    const LodDecision contrast = policy.choose(large_error);
    valid &= expect(contrast.refine && contrast.force_finer_for_appearance,
                    "Thin silhouettes and high-contrast records must force finer traversal");

    large_error.appearance_variation = false;
    large_error.emissive_importance = 1.0;
    const LodDecision emissive = policy.choose(large_error);
    valid &= expect(emissive.refine && emissive.force_finer_for_appearance,
                    "Potentially filtered emissive detail must force finer traversal");

    large_error.emissive_importance = 0.0;
    large_error.geometric_error = 1.0;
    large_error.refinement_was_requested = true;
    const LodDecision retained_request = policy.choose(large_error);
    large_error.refinement_was_requested = false;
    const LodDecision new_request = policy.choose(large_error);
    valid &= expect(retained_request.refinement_threshold_pixels
                        < new_request.refinement_threshold_pixels,
                    "Refinement requests must use hysteresis without replacing mip blending");

    return valid ? 0 : 1;
}
