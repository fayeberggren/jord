// The list of pixels on edges, which `find_edges.comp` fills and `trace_edges.comp` goes
// through. Matches src/renderer.rs.
#ifndef EDGES_GLSL
#define EDGES_GLSL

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
#endif
