#version 450
#extension GL_GOOGLE_include_directive : require
#ifndef JORD_INDEPENDENT_REFERENCE
#extension GL_KHR_shader_subgroup_arithmetic : require
#endif

#include "terrain_constants.glsl"

#include "lod_policy.glsl"
#include "page_scene.glsl"

layout(location = 0) in vec2 screen_position;
layout(location = 0) out vec4 fragment_colour;

#include "trace_state.glsl"

bool diagnostic_sample()
{
    return diagnostics_enabled != 0u
        && (uint(gl_FragCoord.x) & 7u) == 0u
        && (uint(gl_FragCoord.y) & 7u) == 0u;
}

#include "page_trace.glsl"
#include "scene_trace.glsl"

void main()
{
#ifndef JORD_INDEPENDENT_REFERENCE
    if (gl_HelperInvocation) {
        return;
    }
#endif
    if (selected_render_mode == 6u) {
        uint test_index = uint(gl_FragCoord.x)
            + uint(gl_FragCoord.y) * uint(round(render_parameters.framebuffer_height
                * render_parameters.aspect_ratio));
        if (test_index < 15625u) {
            // Every combination of origins on, inside, and outside the box,
            // and positive, negative, zero, or nearly parallel directions.
            LocalRay test_ray;
            test_ray.reference_search = false;
            const float directions[5] = float[](-1.0, -1.0e-9, 0.0, 1.0e-9, 1.0);
            for (uint axis = 0u; axis < 3u; ++axis) {
                test_ray.origin[axis] = float(test_index % 5u) - 2.0;
                test_index /= 5u;
                test_ray.direction[axis] = directions[test_index % 5u];
                test_index /= 5u;
            }
            float entry, exit, reference_entry, reference_exit;
            ivec3 normal, reference_normal;
            bool hit = intersect_box(test_ray, vec3(-1.0), vec3(1.0), entry, exit, normal);
            bool reference_hit = intersect_box_reference(test_ray, vec3(-1.0), vec3(1.0),
                reference_entry, reference_exit, reference_normal);
            if (hit != reference_hit || (hit && (entry != reference_entry
                    || exit != reference_exit || any(notEqual(normal, reference_normal))))) {
                atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
            }
            Ray logical_ray = Ray(vec3(0.0), test_ray.direction,
                0.0, maximum_float,
                vec2(test_ray.origin.y, test_ray.origin.y + 2.0),
                voxel_edge_length, false);
            vec2 lower = test_ray.origin.xz - vec2(1.0);
            vec2 upper = test_ray.origin.xz + vec2(1.0);
            if (logical_horizontal_overlap(lower, upper, logical_ray)
                != logical_horizontal_overlap_reference(lower, upper, logical_ray)) {
                atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
            }
            uint quadrant_mask = horizontal_quadrant_mask(lower, 2.0, logical_ray);
            for (uint quadrant = 0u; quadrant < 4u; ++quadrant) {
                vec2 quadrant_lower = lower + vec2(float(quadrant & 1u), float(quadrant >> 1u));
                if (((quadrant_mask & (1u << quadrant)) != 0u)
                    != logical_horizontal_overlap_reference(quadrant_lower,
                                                            quadrant_lower + vec2(1.0), logical_ray)) {
                    atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
                }
            }
        }
    }
    Ray centre_ray = make_ray(screen_position);

    if (selected_render_mode == 1u) {
        ExactReference exact = supersampled_exact_reference(screen_position);
        record_exact_incomplete(exact.incomplete);
        fragment_colour = exact.incomplete
            ? mix(exact.colour, vec4(1.0, 0.0, 1.0, 1.0), 0.5)
            : exact.colour;
        return;
    }
    Hit perceptual = perceptual_hit(centre_ray);
    record_surface_residual(centre_ray, perceptual);
    record_projected_error(perceptual);
    if (selected_render_mode == 2u) {
        fragment_colour = perceptual.hit
            ? vec4(perceptual.normal * 0.5 + 0.5, 1.0)
            : vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    if (selected_render_mode == 3u) {
        float depth = perceptual.hit ? 1.0 / (1.0 + perceptual.distance * 0.01) : 0.0;
        fragment_colour = vec4(vec3(depth), 1.0);
        return;
    }
    if (selected_render_mode == 4u) {
        ExactReference exact = supersampled_exact_reference(screen_position);
        record_exact_incomplete(exact.incomplete);
        if (exact.incomplete) {
            fragment_colour = vec4(1.0, 0.0, 1.0, 1.0);
            return;
        }
        vec4 perceptual_colour = shade(centre_ray, perceptual);
        float perceptual_depth = perceptual.hit
            ? 1.0 / (1.0 + perceptual.distance * 0.01)
            : 0.0;
        vec3 perceptual_normal = perceptual.hit
            ? perceptual.normal * 0.5 + 0.5
            : vec3(0.0);
        float perceptual_coverage = perceptual.hit ? perceptual.coverage : 0.0;
        vec4 colour_error = abs(exact.colour - perceptual_colour);
        float depth_error = abs(exact.depth - perceptual_depth);
        float normal_error = length(exact.encoded_normal - perceptual_normal);
        float coverage_error = abs(exact.coverage - perceptual_coverage);
        fragment_colour = vec4(
            max(colour_error.rgb, vec3(depth_error, normal_error, coverage_error)), 1.0);
        return;
    }
    fragment_colour = shade(centre_ray, perceptual);
}
