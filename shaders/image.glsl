// The image being drawn.
#ifndef IMAGE_GLSL
#define IMAGE_GLSL
#include "world.glsl"

// Pixels along each edge of the squares that passes divide the image into.
const int tile = 8;

// Its colours, sRGB-encoded, and how much more rays through the pixel would improve each, from
// 0 to 1.
layout(set = 0, binding = 0, rgba8) uniform image2D colours;

// The finished image, with smooth edges.
layout(set = 0, binding = 5, rgba8) uniform image2D smoothed;

bool is_in_image(ivec2 pixel)
{
    return all(lessThan(pixel, ivec2(frame.image)));
}
// The pixel on one of four sides: left, right, above, or below. At the border of the image, the
// pixel itself.
ivec2 next_pixel(ivec2 pixel, int side)
{
    ivec2 next = pixel;
    next[side / 2] += side % 2 * 2 - 1;
    return clamp(next, ivec2(0), ivec2(frame.image) - 1);
}

const float least_contrast = 0.06;       // Of encoded colours.
// Whether smoothing the step from one colour to another can be seen, if it changes the pixel by
// the share `strength` of it.
bool is_different(vec4 colour, vec4 other, float strength)
{
    vec3 difference = abs(colour.rgb - other.rgb);
    return strength * max(difference.r, max(difference.g, difference.b)) > least_contrast;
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
