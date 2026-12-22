// The loaded world as the GPU sees it, and lookups into it. The layouts match
// src/frame.rs, src/openness.rs, src/renderer.rs, src/streaming.rs, and src/sector.rs.
//
// Positions inside a level are "cells": voxels of that level, counted from the
// level box's origin, always in 0..cell_limit.

const int level_count = 12;
const int scale_count = 14;
const float voxel_edge = 1.0 / 16.0; // Of a full-size voxel, in metres.
const int slots = 64;            // Sectors along each edge of a level.
const int groups = slots / 4;
const int cell_limit = slots * 256;

struct Level {
    ivec3 camera_cell;
    float voxel;             // Edge in metres.
    vec3 camera_fraction;    // Camera position inside its cell.
    float chord;             // Longest stretch of a curved ray treated as straight, in metres.
    ivec3 minimum;           // Cells that are safe to read, with room for neighbours.
    float summit;            // Highest solid of this and all coarser levels above the camera, in metres.
    ivec3 maximum;
    uint origin_slot;        // Table slot of the origin: y, x, z in one byte each.
    int lowest;              // Rows that hold everything solid.
    int highest;
    int buried;              // Rows below this one hold no air.
    float bedrock;           // Lowest air of this and all coarser levels above the camera, in metres.
    uint loaded;
};

// A cube of texels that hold the share of space around the camera that is solid. Those of
// scale n are 4 * 2^n full-size voxels wide.
struct Scale {
    vec3 camera;             // In texels of the wrapping texture.
    float reach;             // Texels in every direction that are filled.
};
struct OpennessJob {
    ivec3 cell;              // First cell to look at, in the box of the scale's level.
    uint texel;              // First texel to write: x, y, z in one byte each.
};

layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Words { uvec2 at[]; };
// What the 4x4x4 children of a tree node, or the sectors of a group, contain.
struct Contents {
    uvec2 occupied;          // Children that are not air.
    uvec2 mixed;             // Children that also hold air. Other occupied ones are solid.
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Node {
    Contents contents;
    uint children;           // Word offset of the mixed children inside the sector.
    uint cone;               // Holds a normal and the spread around it.
    // Two planes at right angles to the normal, measured from the node's middle in cells:
    // all is solid where dot(normal, p) is below `slab.x`, and all is air where it is
    // above `slab.y`.
    vec2 slab;
};
// What rays need to know about a mixed sector before they look inside.
struct Sector {
    uint64_t tree;
    uint cone;               // Both as in the root of the tree.
    uint slab;               // In steps of 1/128, as signed numbers of 16 bits.
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Table { Sector at[]; };
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Frame {
    vec3 right;              // Scaled so that the image spans -1 to 1.
    float planet_radius;
    vec3 up;
    float camera_height;
    vec3 forward;
    float pixel;             // Edge of a pixel at distance one, at the image centre.
    vec2 image;
    float range;             // No ray gets further inside the largest box, in metres.
    uint unused;
    Table table;
    Level levels[level_count];
    Scale scales[scale_count];
    Contents groups[level_count * groups * groups * groups];
    OpennessJob jobs[];
};
// What passes leave for later ones of the same frame.
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer Results {
    uvec3 edge_groups;       // The dispatch of `trace_edges.comp`.
    uint edge_count;
    uint is_camera_inside;   // Solid ground.
    uint edge_pixels[];      // As `packed_edge` stores them.
};

layout(push_constant, scalar) uniform Push {
    Frame frame;
    Results results;
    uint scale_index;
    uint first_job;
};

bool has_bit(uvec2 mask, uint bit)
{
    return ((bit < 32u ? mask.x : mask.y) >> (bit & 31u) & 1u) != 0u;
}
uint count_bits(uvec2 mask)
{
    return bitCount(mask.x) + bitCount(mask.y);
}
// Number of set bits below `bit`.
uint rank(uvec2 mask, uint bit)
{
    uint below = (1u << (bit & 31u)) - 1u;
    return bit < 32u ? bitCount(mask.x & below) : bitCount(mask.x) + bitCount(mask.y & below);
}
// Index of the child that contains a cell, for children of 2^shift cells.
uint child_index(ivec3 cell, int shift)
{
    uvec3 local = bitfieldExtract(uvec3(cell), shift, 2);
    return local.y | local.x << 2 | local.z << 4;
}

Contents read_group(int level, ivec3 cell)
{
    ivec3 group = cell >> 10;
    return frame.groups[((level * groups + group.z) * groups + group.x) * groups + group.y];
}
ivec3 unpack_slot(uint slot)
{
    return ivec3(slot >> 8 & 255u, slot & 255u, slot >> 16);
}
// Where a cell of a level is in the world, in full-size voxels: the same for the same place,
// apart from multiples of `cell_limit`.
ivec3 world_voxel(int level, ivec3 cell)
{
    ivec3 origin = unpack_slot(frame.levels[level].origin_slot) << 8;
    return cell + origin << level;
}
// The mixed sector that contains a cell.
Sector read_sector(int level, uint origin_slot, ivec3 cell)
{
    ivec3 slot = (cell >> 8) + unpack_slot(origin_slot) & slots - 1;
    return frame.table.at[((level * slots + slot.z) * slots + slot.x) * slots + slot.y];
}
vec2 unpacked_slab(uint slab)
{
    return vec2(ivec2(uvec2(slab) << uvec2(16u, 0u)) >> 16) / 128.0;
}
// Word offset of a mixed child, whose own children are 2^shift cells wide.
uint child_offset(uvec2 mixed, uint children, uint child, int shift)
{
    uint index = rank(mixed, child);
    return children + (shift == 0 ? index : index * 4u);
}

// Occupancy of the 4x4x4 cells around a cell. O(1).
uvec2 read_leaf(int level, uint origin_slot, ivec3 cell)
{
    Contents contents = read_group(level, cell);
    uint child = child_index(cell, 8);
    uint64_t sector = 0ul;
    uint children = 0u;
    for (int shift = 6; shift >= 0; shift -= 2) {
        if (!has_bit(contents.mixed, child)) {
            return uvec2(has_bit(contents.occupied, child) ? ~0u : 0u);
        }
        uint offset = 0u;
        if (shift == 6) {
            sector = read_sector(level, origin_slot, cell).tree;
        } else {
            offset = child_offset(contents.mixed, children, child, shift);
        }
        if (shift == 0) {
            return Words(sector).at[offset];
        }
        Node node = Node(sector + uint64_t(offset) * 8ul);
        contents = node.contents;
        children = node.children;
        child = child_index(cell, shift);
    }
    return uvec2(0u);
}

// The flat surface whose voxels a leaf holds: points p from the leaf's centre, in
// cells, with dot(normal, p) == distance. The normal's absolute components are the
// shares of exposed voxel faces along each axis; they are all zero without a plane.
struct Plane {
    vec3 normal;
    float distance;
};
const uint no_plane = 0x80008000u;
Plane read_plane(Words sector, uint offset)
{
    uvec2 stored = sector.at[offset];
    if (stored.x == no_plane) {
        return Plane(vec3(0.0), 0.0);
    }
    // The normal is folded onto an octahedron, whose lower half lies outside its upper one.
    vec2 folded = vec2(ivec2(uvec2(stored.x) << uvec2(16u, 0u)) >> 16) / 32767.0;
    float y = 1.0 - abs(folded.x) - abs(folded.y);
    if (y < 0.0) {
        folded = (1.0 - abs(folded.yx)) * mix(vec2(-1.0), vec2(1.0), greaterThanEqual(folded, vec2(0.0)));
    }
    return Plane(vec3(folded.x, y, folded.y), uintBitsToFloat(stored.y));
}

// Slabs always face up.
vec3 cone_normal(uint cone)
{
    vec2 side = vec2(ivec2(uvec2(cone) << uvec2(20u, 8u)) >> 20) / 2047.0;
    return vec3(side.x, 1.0 - abs(side.x) - abs(side.y), side.y);
}
// How much dot(normal, direction) can differ between the cone's normal and those of the
// planes in its node. More than one if nothing is known.
float cone_spread(uint cone)
{
    return sqrt(2.0) / 254.0 * float(cone >> 24);
}
