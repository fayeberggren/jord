#version 450
#extension GL_GOOGLE_include_directive : require

// Pass 3, SMAANeighborhoodBlendingPS: bilinear filtering mixes each pixel with
// the neighbours its weights select.

#include "smaa/common.glsl"

layout(set = 0, binding = 0) uniform sampler2D colour_texture; // SRGB view: filters linear light
layout(set = 0, binding = 1) uniform sampler2D weights_texture;

layout(location = 0) in vec2 texcoord;
layout(location = 0) out vec4 colour;

void main()
{
    // A pixel stores the weights of its own left and top edges; those of its
    // right and bottom edges are in the neighbours across them.
    vec4 own = textureLod(weights_texture, texcoord, 0.0);
    float right = textureLod(weights_texture, texcoord + vec2(rt_metrics.x, 0.0), 0.0).a;
    float bottom = textureLod(weights_texture, texcoord + vec2(0.0, rt_metrics.y), 0.0).g;
    float left = own.z;
    float top = own.x;

    if (right + bottom + left + top < 1e-5) {
        colour = vec4(textureLod(colour_texture, texcoord, 0.0).rgb, 1.0);
        return;
    }

    bool horizontal = max(right, left) > max(bottom, top);
    vec2 weight = horizontal ? vec2(right, left) : vec2(bottom, top);
    vec2 axis = horizontal ? vec2(rt_metrics.x, 0.0) : vec2(0.0, rt_metrics.y);
    vec2 towards_right_bottom = texcoord + weight.x * axis;
    vec2 towards_left_top = texcoord - weight.y * axis;

    weight /= weight.x + weight.y;
    colour = vec4(weight.x * textureLod(colour_texture, towards_right_bottom, 0.0).rgb
        + weight.y * textureLod(colour_texture, towards_left_top, 0.0).rgb, 1.0);
}
