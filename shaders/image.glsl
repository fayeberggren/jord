// The image being drawn, and the rays through it.

// The image's colours, sRGB-encoded, and how much more rays through the pixel would improve
// each, from 0 to 1.
layout(set = 0, binding = 0, rgba8) uniform image2D colours;
// What the ray through each pixel's centre hit, as `packed_hit` stores it.
layout(set = 0, binding = 1, rgba32ui) uniform uimage2D hits;

const float sky_depth = 1e30;
// Distance along a stored ray in metres.
float hit_distance(uvec4 stored)
{
    return stored.y == 0u ? sky_depth : uintBitsToFloat(stored.z);
}

// Between which distances a ray through each corner of the image's tiles might meet
// anything, beginning one tile before the first pixel.
layout(set = 0, binding = 4, rg32f) uniform image2D beams;
const int tile = 8;
// A cube that a ray meets is also met by one of the 4x4 beams around the ray's tile, if it
// is at least sqrt(2) times as wide as beams are apart. Beams stop at children up to four
// times as wide as that, the step from one size of children to the next, and a tenth more
// for the way through the larger one.
const int beams_per_tile = 4;
const float widest = 4.4 * sqrt(2.0) * float(tile);
float node_width = widest * frame.pixel;

// Between which distances the rays through a tile have to be traced, from the least and
// greatest of its beams. Distances to the same child differ by at most its diagonal.
vec2 safe_range(vec2 beam_range)
{
    float stretch = 1.0 + sqrt(3.0) * node_width;
    return vec2(max(beam_range.x / stretch - 2.0 * voxel_edge, 0.0),
        beam_range.y * stretch + 2.0 * voxel_edge);
}
// The same for the tile that contains a pixel. Empty if only sky can be seen. O(beams).
vec2 tile_range(ivec2 pixel)
{
    vec2 around = vec2(sky_depth, 0.0);
    for (int i = 0; i < beams_per_tile * beams_per_tile; ++i) {
        ivec2 beam = pixel / tile + ivec2(i % beams_per_tile, i / beams_per_tile);
        vec2 range = imageLoad(beams, beam).rg;
        around = vec2(min(around.x, range.x), max(around.y, range.y));
    }
    return safe_range(around);
}

vec3 view_ray(vec2 pixel)
{
    vec2 position = pixel / frame.image * 2.0 - 1.0;
    return normalize(frame.forward + position.x * frame.right - position.y * frame.up);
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

// How `trace_edges.comp` goes through the list of pixels on edges. Matches src/renderer.rs.
const uint edges_per_group = 64u;
const uint greatest_group_count = 65535u;
// A pixel on an edge, and whether the edge is one between near and far.
uint packed_edge(ivec2 pixel, bool has_gap)
{
    return uint(pixel.x) | uint(pixel.y) << 16 | (has_gap ? 1u << 31 : 0u);
}
ivec2 edge_pixel(uint edge)
{
    return ivec2(edge & 0xffffu, edge >> 16 & 0x7fffu);
}
bool edge_has_gap(uint edge)
{
    return edge >> 31 != 0u;
}
