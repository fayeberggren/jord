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

    valid &= expect(near(pixel_footprint(0.0, 85.0, 720), 1.0 / 16.0, 0.0),
                    "A primary ray footprint must never be smaller than one voxel");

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
    valid &= expect(finer_lod(2.0) == 2 && coarser_lod(2.0) == 2
                        && level_blend(2.0) == 0.0,
                    "An exact integer footprint must not blend with an unnecessarily coarser level");
    valid &= expect(finer_lod(2.25) == 2 && coarser_lod(2.25) == 3,
                    "A fractional footprint must retain its adjacent fine and coarse levels");
    valid &= expect(surface_intervals_overlap(100.0, 0.2, 100.3, 0.1),
                    "Overlapping conservative depth intervals may identify one surface");
    valid &= expect(!surface_intervals_overlap(100.0, 0.1, 100.3, 0.1),
                    "Separated conservative depth intervals must not blend through an occluder");

    const double level_25m = continuous_lod(pixel_footprint(25.0, 85.0, 720), 1.0 / 16.0);
    const double level_100m = continuous_lod(pixel_footprint(100.0, 85.0, 720), 1.0 / 16.0);
    const double level_1km = continuous_lod(pixel_footprint(1'000.0, 85.0, 720), 1.0 / 16.0);
    const double level_5km = continuous_lod(pixel_footprint(5'000.0, 85.0, 720), 1.0 / 16.0);
    valid &= expect(level_25m < 0.1,
                    "LOD0/1 transition must begin at approximately 25 metres at 85 degrees and 720p");
    valid &= expect(std::floor(level_100m) == 2.0,
                    "A 100-metre ray must select approximately LOD2 at 85 degrees and 720p");
    valid &= expect(std::floor(level_1km) == 5.0,
                    "A one-kilometre ray must select approximately LOD5 at 85 degrees and 720p");
    valid &= expect(std::floor(level_5km) == 7.0,
                    "A five-kilometre ray must select approximately LOD7 at 85 degrees and 720p");

    const LodDecision coarse_ok = policy.choose({
        .node_lod = 8,
        .ray_distance = 4'000.0,
        .vertical_fov_degrees = 85.0,
        .framebuffer_height = 720,
        .geometric_error = 0.1,
        .curvature_error = 0.1,
        .appearance_variation = false,
        .emissive_importance = 0.0,
        .has_resident_child = true,
    });
    valid &= expect(!coarse_ok.force_finer_for_error,
                    "A bounded coarse record below 0.25 pixels may remain resident");
    valid &= expect(coarse_ok.refine && !coarse_ok.render_page,
                    "The coarse blend level must still descend to the fine footprint level");

    LodSelectionInput large_error{
        .node_lod = 8,
        .ray_distance = 4'000.0,
        .vertical_fov_degrees = 85.0,
        .framebuffer_height = 720,
        .geometric_error = 4.0,
        .curvature_error = 1.0,
        .appearance_variation = false,
        .emissive_importance = 0.0,
        .has_resident_child = false,
    };
    const LodDecision refine = policy.choose(large_error);
    valid &= expect(refine.refine && !refine.render_page
                        && refine.force_finer_for_error,
                    "Missing fine data must request refinement without drawing an out-of-budget parent");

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
    large_error.has_resident_child = true;
    const LodDecision resident_child = policy.choose(large_error);
    large_error.has_resident_child = false;
    const LodDecision missing_child = policy.choose(large_error);
    valid &= expect(resident_child.refinement_threshold_pixels
                        < missing_child.refinement_threshold_pixels,
                    "Resident children must retain refinement hysteresis without replacing mip blending");

    return valid ? 0 : 1;
}
