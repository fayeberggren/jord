// Between which distances the rays through each part of the image might meet anything.
#ifndef BEAMS_GLSL
#define BEAMS_GLSL
#include "image.glsl"
#include "rays.glsl"
#include "world.glsl"

// Those of a beam through each corner of the image's tiles, beginning one tile before the
// first pixel: metres, with nothing between them if the beam meets nothing.
layout(set = 0, binding = 4, rg32f) uniform image2D beams;
// The rays through a tile rely on the 4x4 beams around it.
const int beams_per_tile = 4;
// A cube that a ray meets is also met by one of those beams if it is at least sqrt(2) times as
// wide as beams are apart. Beams stop at children up to four times as wide as that, the step
// from one size of children to the next, and a tenth more for the way through the larger one.
// Relative to the distance.
float node_width = 4.4 * sqrt(2.0) * float(tile) * frame.pixel;
// How far a ray can be from a beam that it relies on, as a share of `node_width`: up to two
// tiles along each axis, which is 0.45, and some more for rounding.
const float beam_spread = 0.6;

// One of the beams around a tile.
vec2 beam_around(ivec2 of_tile, int index)
{
    return imageLoad(beams, of_tile + ivec2(index % beams_per_tile, index / beams_per_tile)).rg;
}
const vec2 empty_range = vec2(endless, 0.0);
vec2 widened(vec2 range, vec2 other)
{
    return vec2(min(range.x, other.x), max(range.y, other.y));
}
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
    vec2 range = empty_range;
    for (int i = 0; i < beams_per_tile * beams_per_tile; ++i) {
        range = widened(range, beam_around(pixel / tile, i));
    }
    return safe_range(range);
}
#endif
