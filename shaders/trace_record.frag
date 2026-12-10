#version 450
#extension GL_GOOGLE_include_directive : require

#include "terrain_constants.glsl"
#include "lod_policy.glsl"
#include "page_scene.glsl"

layout(location = 0) in vec2 screen_position;
layout(location = 0) out vec4 fragment_colour;

#include "trace_state.glsl"
#include "trace_replay.glsl"

bool diagnostic_sample()
{
    return diagnostics_enabled != 0u
        && (uint(gl_FragCoord.x) & 7u) == 0u
        && (uint(gl_FragCoord.y) & 7u) == 0u;
}

void record_page_trace(uint page_index, Ray ray, float entry, float exit, Hit hit)
{
    if (ray.reference_search) {
        return;
    }
    uvec2 pixel = uvec2(gl_FragCoord.xy);
    if ((pixel.x & 7u) != 0u || (pixel.y & 7u) != 0u) {
        return;
    }
    uint record_index = atomicAdd(trace_control.header.x, 1u);
    if (record_index >= trace_capacity()) {
        atomicAdd(trace_control.header.y, 1u);
        return;
    }
    trace_records.records[record_index] = TraceRecord(
        vec4(ray.origin, ray.minimum_distance),
        vec4(ray.direction, ray.maximum_distance),
        vec4(ray.logical_interval, entry, exit),
        uvec4(page_index, uint(ray.reference_search), pixel),
        trace_hit_words(hit));
}

#include "page_trace.glsl"
#define JORD_RECORD_PAGE_TRACE(page_index, ray, entry, exit, hit) record_page_trace(page_index, ray, entry, exit, hit)
#include "scene_trace.glsl"

void main()
{
    if (gl_HelperInvocation) {
        return;
    }
    // Capture the production ray math and per-ray work with independent scheduling.
    Ray centre_ray = make_ray(screen_position);
    Hit perceptual = perceptual_hit(centre_ray);
    record_surface_residual(centre_ray, perceptual);
    record_projected_error(perceptual);
    fragment_colour = shade(centre_ray, perceptual);
}
