#version 450
#extension GL_GOOGLE_include_directive : require

// Pass 1, SMAAColorEdgeDetectionPS: red marks an edge on the pixel's left
// border, green one on its top border. Discarded pixels keep the cleared zero.

#include "smaa/common.glsl"

layout(set = 0, binding = 0) uniform sampler2D colour_texture; // sRGB-encoded values

layout(location = 0) in vec2 texcoord;
layout(location = 0) out vec2 edges;

vec3 colour_at(vec2 pixel_offset)
{
    return textureLod(colour_texture, texcoord + pixel_offset * rt_metrics.xy, 0.0).rgb;
}

float colour_delta(vec3 a, vec3 b)
{
    vec3 delta = abs(a - b);
    return max(max(delta.r, delta.g), delta.b);
}

void main()
{
    vec3 centre = colour_at(vec2(0.0, 0.0));
    vec2 left_top_delta = vec2(
        colour_delta(centre, colour_at(vec2(-1.0, 0.0))),
        colour_delta(centre, colour_at(vec2(0.0, -1.0))));

    edges = step(vec2(smaa_threshold), left_top_delta);
    if (edges.x + edges.y == 0.0) {
        discard;
    }

    vec2 right_bottom_delta = vec2(
        colour_delta(centre, colour_at(vec2(1.0, 0.0))),
        colour_delta(centre, colour_at(vec2(0.0, 1.0))));

    // The reference compares these with the centre, not with the pixel between.
    vec2 second_left_top_delta = vec2(
        colour_delta(centre, colour_at(vec2(-2.0, 0.0))),
        colour_delta(centre, colour_at(vec2(0.0, -2.0))));

    // Local contrast adaptation: a much stronger edge nearby hides this one.
    vec2 max_delta = max(max(left_top_delta, right_bottom_delta), second_left_top_delta);
    float final_delta = max(max_delta.x, max_delta.y);
    edges *= step(final_delta, smaa_local_contrast_factor * left_top_delta);
}
