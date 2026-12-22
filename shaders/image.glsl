// The image being drawn.
#ifndef IMAGE_GLSL
#define IMAGE_GLSL
#include "world.glsl"

// Pixels along each edge of the squares that passes divide the image into.
const int tile = 8;

// Its colours, sRGB-encoded, and how much more rays through the pixel would improve each, from
// 0 to 1.
layout(set = 0, binding = 0, rgba8) uniform image2D colours;

bool is_in_image(ivec2 pixel)
{
    return all(lessThan(pixel, ivec2(frame.image)));
}

// Linear light to sRGB-encoded values, and back.
vec3 encoded(vec3 light)
{
    return mix(1.055 * pow(light, vec3(1.0 / 2.4)) - 0.055, light * 12.92,
        lessThanEqual(light, vec3(0.0031308)));
}
vec3 decoded(vec3 value)
{
    return mix(pow((value + 0.055) / 1.055, vec3(2.4)), value / 12.92,
        lessThanEqual(value, vec3(0.04045)));
}
#endif
