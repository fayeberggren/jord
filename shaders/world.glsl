// The loaded world as the GPU sees it, and lookups into it. The layouts match
// src/frame.rs, src/openness.rs, src/renderer.rs, src/streaming.rs, src/sector.rs, src/surface.rs,
// src/starlight.rs, src/glow.rs, and src/gas.rs.
//
// The planet lies in memory as a flat map, on which full-size voxels are cubes of size one.
// Positions there count from the camera, along x and z of the map and upwards along y. The
// camera's own directions have the same axes, but lead through space, in metres.
//
// Positions inside a level are "cells": voxels of that level, counted from the
// level box's origin, always in 0..cell_limit.
#ifndef WORLD_GLSL
#define WORLD_GLSL
#extension GL_EXT_buffer_reference2 : require
#extension GL_EXT_scalar_block_layout : require
#extension GL_EXT_shader_explicit_arithmetic_types_int64 : require
#extension GL_EXT_control_flow_attributes : require

const int level_count = 14;
const int scale_count = 14;
const int path_terms = 7;
const float path_reach = 0.25;
const int corner_terms = 8;
const int most_balls = 24;
const int star_classes = 14;
const int dot_lists = 24;        // Those of the classes of stars, and then of galaxies.
const int most_galaxies = 128;
const int wisps_sizes = 6;
const int profile_steps = 16;
const int slots = 64;            // Sectors along each edge of a level.
const int groups = slots / 4;
const int cell_limit = slots * 256;

struct Level {
    ivec3 camera_cell;
    float voxel;             // Edge in full-size voxels.
    vec3 camera_fraction;    // Camera position inside its cell.
    // How far a ray is as good as straight, as a share of its distance from the planet's centre.
    float chord;
    ivec3 minimum;           // Cells that are safe to read, with room for neighbours.
    float summit;            // Highest solid of this and all coarser levels.
    ivec3 maximum;
    uint origin_slot;        // Table slot of the origin: y, x, z in one byte each.
    int lowest;              // Rows that hold everything solid.
    int highest;
    int buried;              // Rows below this one hold no air.
    float bedrock;           // Lowest air of this and all coarser levels.
    uint loaded;
    float waves;             // The shortest of the ground that it shows, in full-size voxels.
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
    uint cone;               // As in the root of the tree.
    uint slab;               // The root's, in steps of 1/128, as signed numbers of 16 bits.
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Table { Sector at[]; };
// The map around a corner of the cube, as `Corner` in src/globe.rs. Points are as in `Sight`,
// and other lengths are in voxels.
struct Corner {
    vec2 point;
    vec2 closeness;          // One divided by the point.
    float size2;             // Square of its length.
    vec2 cube;
    vec2 scale;
    vec2 place;
    // Points for which the products with both are positive lie behind another corner.
    vec2 gates[2];
    vec2 pivot;              // The place of that,
    vec2 turn;               // and by how much the map is turned there.
};
// The star, or a body that is lit by it, as in src/sky.rs. The planet itself is one as well: behind
// its voxels, it is a smooth ball.
struct Ball {
    vec3 way;                // From the camera to its middle, in metres.
    float radius;
    vec3 sun;                // The direction from there to the star.
    float tangent;           // Metres from the camera to where rays touch it.
    // The dot that stands for it if it is too small to be seen as a ball:
    vec2 pixel;              // where that is in the image,
    float size;              // the ball's radius in pixels,
    float dot_light;         // how bright the dot is,
    float dot_width;         // and its width in pixels.
    float is_lit;            // Zero for a ball that only hides what is behind it.
    float glow;              // One for a star.
    vec3 colour;             // Of its light.
    float roughness;         // As in `Plane`, for all of its hills.
};
// As in src/dots.rs.
struct Dot {
    ivec3 place;             // In units of its list.
    // Its light one unit away, relative to that of a star of magnitude zero, as 1024 times the binary
    // logarithm in 16 bits, and then what depends on whether it is a star or a galaxy.
    uint light;
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Dots { Dot at[]; };
// The stars or the galaxies of one class that can be seen, as in src/starlight.rs.
struct DotList {
    Dots dots;
    ivec3 camera;            // Where the camera is in units of the list: whole ones,
    uint count;
    vec3 camera_fraction;    // and the rest.
    uint own;                // The star of the bodies, which is one of the balls.
    vec3 motion;             // The camera's way since the last image, in the same units.
    float share;             // How much of their light the dots show.
    float unit;              // In parsecs.
    float least_light;       // That of the faintest dots to be shown, which are black.
};
// A galaxy that is more than a dot, as in src/glow.rs and src/galaxy.rs. Lengths are in parsecs, along
// its own axes from its middle.
struct Galaxy {
    vec3 axes[3];            // Along those that count for stars.
    float bounds;            // Nothing that can be seen is further from its middle.
    vec3 camera;
    // Where the camera is from a corner of its largest brick, along the axes that count for stars: numbers
    // of 128 bits that count steps of 2^-32 metres.
    uvec4 corner[3];
    uint gas_root;           // Which of the frame's has that brick.
    float share;             // How much of its light it gives. The rest is that of a dot.
    // How much light a pixel shows for each parsec that is as full of old stars, of young ones, and
    // of shining hydrogen as the space around the sun, and from how many parsecs away half of that of
    // stars comes from those that are drawn as dots.
    vec3 light[3];
    vec2 resolved;
    float reach;             // Of its map, or zero without a disc.
    float disc_length;
    float thickness;
    vec4 warp;
    float bulge_density;
    vec3 bulge_size;
    float bulge_cusp;
    float bulge_bend;
    float bulge_power;
    float bar_density;
    vec3 bar_size;
    vec2 bar_end;
    vec2 bar_turn;
    float halo_density;
    float halo_size;
    vec2 small_map;          // The layer that holds the map, and one, or zero without a map.
    vec2 large_map;
    uint profile[2 * profile_steps];
};
// All bricks of gas, as in gas.glsl.
layout(buffer_reference) buffer Gas;
// The largest brick of a galaxy, as in src/gas.rs.
struct GasRoot {
    uint galaxy;             // Which one it is among those of the frame.
    uint life;               // Zero without any, and another number for each galaxy that takes its place.
    uint version;            // Another number whenever the galaxy looks different.
    uint level;
    // How bright a parsec is that is as full of old stars, of young ones, and of shining hydrogen as the
    // space around the sun, and how much of that is shown.
    vec3 brightness;
    float exposure;
};
// Which small voxels are in front of each tile of the image, and which large ones in front of each area, the closest
// ones first, with the brick and the eighth of it that each piece is, as in gas.glsl. Each list takes as many blocks as it needs.
const uint block_pieces = 64u;
struct Block {
    uint pieces[block_pieces];
    uint next;               // The one with the pieces after these.
};
struct TileGas {
    uint count;
    uint first_block;
    // How much light gets to the camera from there in the mean, or less than zero where the ground hides all of
    // it. Only for tiles.
    float light;
};
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer TilesGas {
    uint block_count;        // Those that are taken,
    uint blocks_there;       // and those that there are.
    TileGas lists[];         // One for each tile, and then one for each area.
};
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer Pieces { Block blocks[]; };
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Frame {
    vec3 right;              // Scaled so that the image spans -1 to 1.
    float radius;            // Of the planet at sea level, in voxels as high as there.
    vec3 up;
    float distance;          // From the planet's centre to the camera, in metres.
    vec3 forward;
    float pixel;             // Edge of a pixel at distance one, at the image centre.
    vec3 sun;                // The direction to it, of length one.
    vec2 image;
    float range;             // No ray meets terrain further away, in metres,
    float top;               // or further than this from the planet's centre.
    float roughness;         // As in `Plane`, for all of the planet's hills.
    float broadest_waves;    // Of the ground, in full-size voxels.
    vec3 axes[3];            // Of the cube that the planet's grid comes from.
    // Only these levels are loaded, up to but without the last one.
    uint first_level;
    uint end_level;
    uint corner_count;       // Of the corners that rays may get close to, closest first.
    uint ball_count;
    Table table;
    // For places closer than any corner: a power series of how far it is to the closest one.
    vec2 chart[path_terms];
    Corner corners[8];
    float cap;               // How far the caps around corners reach,
    float cap_angle;         // and that as seen from the planet's centre.
    vec2 from_corner;        // The way from the closest corner to the camera, but for the cap.
    Ball balls[most_balls];  // Those further back come first.
    DotList dots[dot_lists];
    // The camera's directions along the axes that count for stars: right, down, and forward. The
    // first two are as long as something that is as far away as wide has pixels.
    vec3 star_axes[3];
    vec3 wisps[wisps_sizes]; // Where the camera is in the cube of `contents.glsl` for each size.
    uint galaxy_count;
    uint host;               // Which galaxy the stars belong to, or no number of one.
    float smallest_galaxy;   // Those that look no larger than so many radians are dots.
    Galaxy galaxies[most_galaxies]; // The closest one comes first.
    GasRoot gas_roots[most_galaxies];
    Gas gas_bricks;
    TilesGas tiles_gas;
    Pieces pieces;
    Level levels[level_count];
    Scale scales[scale_count];
    Contents groups[level_count * groups * groups * groups];
    OpennessJob jobs[];
};
// The length of a list of pixels, and the dispatch that goes through it.
struct PixelList {
    uvec3 groups;
    uint count;
};
// What passes leave for later ones of the same frame.
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer Results {
    PixelList lists[2];
    uint is_camera_inside;   // Solid ground.
    uint listed[];           // One list after the other, as `packed_edge` stores pixels.
};

layout(push_constant, scalar) uniform Push {
    Frame frame;
    Results results;
    uint scale_index;        // Or that of a list of dots.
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
// Two signed numbers of `width` bits each, the first in the lowest bits.
vec2 low_and_high(uint packed, int width)
{
    int both = int(packed);
    return vec2(bitfieldExtract(both, 0, width), bitfieldExtract(both, width, width));
}
// Index of the child that contains a cell, for children of 2^shift cells.
uint child_index(ivec3 cell, int shift)
{
    uvec3 local = bitfieldExtract(uvec3(cell), shift, 2);
    return local.y | local.x << 2 | local.z << 4;
}

// The two axes that a face is wide along.
ivec2 face_axes(int axis)
{
    return ivec2(axis == 0 ? 1 : 0, axis == 2 ? 1 : 2);
}

// Safe for any cell: those outside the level wrap around, as they do in `read_sector`.
Contents read_group(int level, ivec3 cell)
{
    ivec3 group = cell >> 10 & groups - 1;
    return frame.groups[((level * groups + group.z) * groups + group.x) * groups + group.y];
}
ivec3 unpack_slot(uint slot)
{
    return ivec3(slot >> 8 & 255u, slot & 255u, slot >> 16);
}
// Where a cell of a level is on the map, in full-size voxels, apart from multiples of
// `cell_limit`.
ivec3 world_voxel(int level, ivec3 cell)
{
    ivec3 origin = unpack_slot(frame.levels[level].origin_slot) << 8;
    return cell + origin << level;
}
// The mixed sector that contains a cell. Callers have read the level's `origin_slot` before, and
// reading it for each cell would cost time.
Sector read_sector(int level, uint origin_slot, ivec3 cell)
{
    ivec3 slot = (cell >> 8) + unpack_slot(origin_slot) & slots - 1;
    return frame.table.at[((level * slots + slot.z) * slots + slot.x) * slots + slot.y];
}
const float table_slab_scale = 128.0;
vec2 unpacked_slab(uint slab)
{
    return low_and_high(slab, 16) / table_slab_scale;
}
// Word offset of a mixed child, whose own children are 2^shift cells wide.
uint child_offset(uvec2 mixed, uint children, uint child, int shift)
{
    uint index = rank(mixed, child);
    return children + (shift == 0 ? index : index * 4u);
}

Node node_at(uint64_t sector, uint offset)
{
    return Node(sector + uint64_t(offset) * 8ul);
}

// The smallest stored node around a cell, or the group if it lies in no mixed sector.
struct Place {
    uint64_t sector;
    Contents contents;
    uint children;
    int shift;               // Its children are 2^shift cells wide.
};
// O(1).
Place find_place(int level, uint origin_slot, ivec3 cell)
{
    Place place;
    place.contents = read_group(level, cell);
    place.shift = 8;
    uint child = child_index(cell, 8);
    while (place.shift > 2 && has_bit(place.contents.mixed, child)) {
        uint offset = 0u;
        if (place.shift == 8) {
            place.sector = read_sector(level, origin_slot, cell).tree;
        } else {
            offset = child_offset(place.contents.mixed, place.children, child, place.shift - 2);
        }
        Node node = node_at(place.sector, offset);
        place.contents = node.contents;
        place.children = node.children;
        place.shift -= 2;
        child = child_index(cell, place.shift);
    }
    return place;
}
// Occupancy of the 4x4x4 cells around a cell that `find_place` was given. O(1).
uvec2 leaf_at(Place place, ivec3 cell)
{
    uint child = child_index(cell, place.shift);
    if (!has_bit(place.contents.mixed, child)) {
        return uvec2(has_bit(place.contents.occupied, child) ? ~0u : 0u);
    }
    return Words(place.sector).at[place.children + rank(place.contents.mixed, child)];
}
uvec2 read_leaf(int level, uint origin_slot, ivec3 cell)
{
    return leaf_at(find_place(level, origin_slot, cell), cell);
}
// The same where `place` belongs to a cell near by, which often is the place of both.
uvec2 read_leaf_near(Place place, ivec3 near, int level, uint origin_slot, ivec3 cell)
{
    ivec3 changed = (cell ^ near) >> place.shift + 2;
    bool is_same = (changed.x | changed.y | changed.z) == 0
        && (place.shift == 2 || !has_bit(place.contents.mixed, child_index(cell, place.shift)));
    return is_same ? leaf_at(place, cell) : read_leaf(level, origin_slot, cell);
}

// Whether a position on the map is in solid ground at the finest level that is loaded there.
// O(levels).
bool is_solid_at(vec3 position)
{
    [[dont_unroll]] for (int index = int(frame.first_level); index < int(frame.end_level); ++index) {
        if (frame.levels[index].loaded != 0u) {
            Level level = frame.levels[index];
            ivec3 cell = level.camera_cell
                + ivec3(floor(position / level.voxel + level.camera_fraction));
            if (all(greaterThanEqual(cell, level.minimum)) && all(lessThan(cell, level.maximum))) {
                return has_bit(read_leaf(index, level.origin_slot, cell), child_index(cell, 0));
            }
        }
    }
    return false;
}

// The flat surface whose voxels a leaf holds: points p from the leaf's centre, in
// cells, with dot(normal, p) == distance. The normal's absolute components are the
// shares of exposed voxel faces along each axis; they are all zero without a plane.
struct Plane {
    vec3 normal;
    float distance;
    // How far the slopes of the ground that the level leaves out are spread around the plane's,
    // along x and z: the standard deviation, in metres for each metre.
    float roughness;
};
const uint no_plane = 0x80008000u;
const float plane_normal_scale = 32767.0;
const float roughness_scale = 512.0;
Plane read_plane(Words sector, uint offset)
{
    uvec2 stored = sector.at[offset];
    if (stored.x == no_plane) {
        return Plane(vec3(0.0), 0.0, 0.0);
    }
    // The normal is folded onto an octahedron, whose lower half lies outside its upper one.
    vec2 folded = low_and_high(stored.x, 16) / plane_normal_scale;
    float y = 1.0 - abs(folded.x) - abs(folded.y);
    if (y < 0.0) {
        folded = (1.0 - abs(folded.yx)) * mix(vec2(-1.0), vec2(1.0), greaterThanEqual(folded, vec2(0.0)));
    }
    // The roughness takes the last digits of the distance, which are too small to matter.
    return Plane(vec3(folded.x, y, folded.y), uintBitsToFloat(stored.y),
        float(stored.y & 255u) / roughness_scale);
}

const float slab_normal_scale = 2047.0;
const float cone_spread_scale = 254.0;
// Slabs always face up.
vec3 cone_normal(uint cone)
{
    vec2 side = low_and_high(cone, 12) / slab_normal_scale;
    return vec3(side.x, 1.0 - abs(side.x) - abs(side.y), side.y);
}
// How much dot(normal, direction) can differ between the cone's normal and those of the
// planes in its node. More than one if nothing is known.
float cone_spread(uint cone)
{
    return sqrt(2.0) / cone_spread_scale * float(cone >> 24);
}
#endif
