// Lists of pixels, each gone through by a later pass. Match src/renderer.rs.
#ifndef LISTS_GLSL
#define LISTS_GLSL
#include "world.glsl"

// Those on edges between faces of full-size voxels, for `smooth_edges.comp`.
const uint clear_edges = 0u;
// Those on edges that only more rays can describe, for `trace_edges.comp`.
const uint unclear_edges = 1u;
// Large squares of the glow in which it is uneven, for `refine_glow.comp`. A list of small ones follows.
const uint uneven_glow = 2u;

const uint listed_per_group = 64u;
// That every device allows in one dispatch.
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
// How much of what more rays find a listed pixel takes on: what a surface shows of its smallest
// voxels is smooth already.
float edge_strength(uint edge, vec4 colour)
{
    return edge >> 31 != 0u ? 1.0 : colour.a;
}

// The first two have room for every pixel, and the third one for every large square.
uint list_start(uint list)
{
    uvec2 image = uvec2(frame.image);
    uvec2 squares = (image + 3u) / 4u;
    return min(list, 2u) * image.x * image.y + (list > 2u ? squares.x * squares.y : 0u);
}
void add_to_list(uint list, uint pixel)
{
    uint index = atomicAdd(results.lists[list].count, 1u);
    if (index < greatest_group_count * listed_per_group) {
        results.listed[list_start(list) + index] = pixel;
        if (index % listed_per_group == 0u) {
            atomicAdd(results.lists[list].groups.x, 1u);
        }
    }
}
// Of a pass that goes through a list: the entry number `index` of this group, if there is one.
bool is_listed(uint list, uint index, out uint pixel)
{
    index += gl_WorkGroupID.x * listed_per_group;
    bool is_there = index < results.lists[list].count;
    pixel = is_there ? results.listed[list_start(list) + index] : 0u;
    return is_there;
}
#endif
