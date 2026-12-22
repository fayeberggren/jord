// Lists of pixels on edges, each gone through by a later pass. Match src/renderer.rs.
#ifndef EDGES_GLSL
#define EDGES_GLSL
#include "world.glsl"

// Those between faces of full-size voxels, for `smooth_edges.comp`.
const uint clear_edges = 0u;
// Those that only more rays can describe, for `trace_edges.comp`.
const uint unclear_edges = 1u;

const uint edges_per_group = 64u;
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

uint list_start(uint list)
{
    return list * uint(frame.image.x) * uint(frame.image.y);
}
void list_edge(uint list, uint edge)
{
    uint index = atomicAdd(results.lists[list].count, 1u);
    if (index < greatest_group_count * edges_per_group) {
        results.listed[list_start(list) + index] = edge;
        if (index % edges_per_group == 0u) {
            atomicAdd(results.lists[list].groups.x, 1u);
        }
    }
}
// Of a pass that goes through a list: the edge number `index` of this group, if there is one.
bool is_edge_listed(uint list, uint index, out uint edge)
{
    index += gl_WorkGroupID.x * edges_per_group;
    bool is_listed = index < results.lists[list].count;
    edge = is_listed ? results.listed[list_start(list) + index] : 0u;
    return is_listed;
}
#endif
