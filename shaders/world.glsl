// The loaded world as the GPU sees it, and lookups into it. The layouts match
// src/frame.rs, src/ground.rs, src/column.rs, src/pose.rs, src/openness.rs, src/renderer.rs,
// src/surface.rs, src/starlight.rs, src/glow.rs, and src/gas.rs.
//
// Places in space lie along the axes of the cube that the planet's grid comes from, in metres. The
// grid itself has a flat part for each face of that cube. A "cell" is a voxel of some level there,
// counted along x and z from the face's lowest corner and along y from sea level.
#ifndef WORLD_GLSL
#define WORLD_GLSL
#extension GL_EXT_buffer_reference2 : require
#extension GL_EXT_scalar_block_layout : require
#extension GL_EXT_shader_explicit_arithmetic_types_int64 : require
#extension GL_EXT_control_flow_attributes : require

const int level_count = 14;
const int scale_count = 14;
const int most_balls = 24;
const int star_classes = 14;
const int dot_lists = 24;        // Those of the classes of stars, and then of galaxies.
const int most_galaxies = 128;
const int wisps_sizes = 6;
const int profile_steps = 16;
const int sector_shift = 8;      // Sectors are 2^8 cells wide,
const int chunk_edge = 64;       // and chunks so many.
const int face_count = 6;

// Where a piece of ground is, as `Pose` in src/pose.rs.
struct Pose {
    i64vec3 place;           // The middle of the piece, from the planet's centre, as `Frame.place`.
    vec3 cells[3];           // Cells along x, y, and z for each metre.
    // Word offsets in the column: of the tree of its sector, of its chunk's node there, and of its
    // bend, or zero.
    uint tree;
    uint node;
    uint bend;
    ivec3 origin;            // The chunk's lowest cell. Its x and z count from the column's.
    uint least;              // The piece's lowest cell in the chunk: x, y, z in one byte each,
    uint most;               // and the one behind its highest.
    // Where faces that look along x do so, as if cells were cubes, and by how much that turns around
    // what is up there for each cell along x and z from the middle.
    vec3 face_x;
    vec2 twist;
    float crowding;          // The most full-size voxels that a metre can lead across.
    // How many voxels upwards a rise of one metre for each along the ground is for each along it.
    float steepness;
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Poses { Pose at[]; };
// By how much the grid is bent away from where the matrix of a pose leads, as in src/pose.rs.
struct Bend {
    vec3 xx;
    vec3 zz;
    vec3 xz;
    float rise;
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Bends { Bend bend; };
// Steps of places for each metre.
const float place_scale = 16777216.0;

// A column of ground that is shown and may be in view, or a part of its pieces.
const uint column_poses = 32u;
struct Column {
    uint64_t address;
    uint first_pose;         // As word offset.
    uint pose_count;         // Up to `column_poses`.
    // A ball around all of it, from the camera.
    vec3 middle;
    float radius;
    float near;              // Metres to the ball. Those further back come later.
    uint kind;               // As `kind_of` makes it.
    int x;                   // In sectors.
    int z;
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Columns { Column at[]; };
// Any column that is loaded, or none if its address is zero.
struct Known {
    uint64_t address;
    uint kind;
    int x;
    int z;
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer KnownColumns { Known at[]; };

// A piece of a chunk as this frame sees it. Depths are metres along the camera's `forward`.
struct Placed {
    vec3 eye;                // Where the camera is, in the chunk's cells from its lowest corner.
    uint kind;               // As `kind_of` makes it, and `is_bent`.
    // What a ray crosses for each metre of depth, in cells: in the middle of the image, and what each
    // pixel to the right and down adds to that.
    vec3 ahead;
    uint least;              // As in the pose.
    vec3 right;
    uint most;
    vec3 down;
    uint children;           // As the chunk's node has these.
    uvec2 occupied;
    uvec2 mixed;
    uint64_t tree;           // Of its sector.
    uint64_t pose;
    vec3 normal;             // Of the slab around the surface,
    float air;               // above which the chunk only has air, as `Node.slab.y`.
    ivec3 origin;            // Its lowest cell.
    uint bend;               // How many words the bend is before the tree, if it has one.
};
const uint is_bent = 256u;
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer PlacedPieces { Placed at[]; };

// The pieces that rays through each area of the image may meet, in blocks. The first ones belong to
// the areas in their order.
const uint ground_block_pieces = 64u;
struct GroundBlock {
    uint pieces[ground_block_pieces];
    uint count;
    uint next;               // The one with those after these, or as below.
    float near_of_rest;      // How close these can be, in metres.
};
// The next pieces are in no block, but all those of the columns from one on.
const uint is_direct = 0x80000000u;
const uint no_block = 0xffffffffu;
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer GroundBlocks {
    uint count;              // Those that are taken,
    uint there;              // and those that there are.
    GroundBlock at[];
};
// The first pieces that rays through a tile of the image may meet, closest first, and in which
// block those after them are.
const uint tile_pieces = 13u;
struct TileGround {
    uint count;
    uint rest;
    float near_of_rest;
    uint pieces[tile_pieces];
};
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer TilesGround { TileGround at[]; };

// Where the camera is on a face of the cube as a square of the map around the camera shows it, and
// how the face lies there. Light from all around is measured along the axes of that map.
struct Eye {
    ivec3 voxel;             // Full-size ones,
    vec3 fraction;           // and the place inside of it.
    uint turn;               // From the face to the map.
    vec3 side;               // Rays on this side of the camera get to the face there. Zero for the
                             // first one of a face, which all others do.
};
// Squares that may show the same face, and those of all faces.
const int face_eyes = 3;
const int eye_count = 18;

// A cube of texels that hold the share of space around the camera that is solid. Those of
// scale n are 4 * 2^n full-size voxels wide.
struct Scale {
    vec3 camera;             // In texels of the wrapping texture.
    float reach;             // Texels in every direction that are filled.
};
struct OpennessJob {
    ivec3 cell;              // First cell to look at, of the scale's level.
    uint texel;              // First texel to write: x, y, z in one byte each.
    uint turn;               // From the texels to the face. `no_face` where there is none.
};

layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Words { uvec2 at[]; };
// What the 4x4x4 children of a tree node contain.
struct Contents {
    uvec2 occupied;          // Children that are not air.
    uvec2 mixed;             // Children that also hold air. Other occupied ones are solid.
};
layout(buffer_reference, scalar, buffer_reference_align = 8) readonly buffer Node {
    Contents contents;
    uint children;           // Word offset of the mixed children inside the sector's tree.
    uint cone;               // Holds a normal and the spread around it.
    // Two planes at right angles to the normal, measured from the node's middle in cells:
    // all is solid where dot(normal, p) is below `slab.x`, and all is air where it is
    // above `slab.y`.
    vec2 slab;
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
    float distance;          // From the planet's centre to the camera, in metres.
    vec3 up;
    float pixel;             // Edge of a pixel at distance one, at the image centre.
    vec3 forward;
    float roughness;         // As in `Plane`, for all of the planet's hills.
    vec3 sun;                // The direction to it, of length one.
    float broadest_waves;    // Of the ground, in full-size voxels.
    vec3 camera;             // From the planet's centre, in metres,
    uint column_count;
    i64vec3 place;           // and exactly, in steps of 1 / `place_scale` metres.
    Columns columns;
    KnownColumns known;
    PlacedPieces placed;
    GroundBlocks ground_blocks;
    TilesGround tiles_ground;
    uint64_t own_column;     // The one that the camera is in or above, or zero.
    ivec3 own_cell;          // Where in it the camera is.
    int edge;                // Full-size voxels along each edge of a face.
    vec2 image;
    // What lies beside each face: on the lower and the upper side along x, and then along z.
    uint sides[4 * face_count];
    Eye eyes[eye_count];
    // How far away ground may be, in metres, and still be divided into full-size voxels. Voxels twice
    // as wide are divided up to twice as far away.
    float reach;
    uint known_places;       // Those in `known`, a power of two.
    uint ball_count;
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
    Scale scales[scale_count];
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

// Word offset of a mixed child, whose own children are 2^shift cells wide.
uint child_offset(uvec2 mixed, uint children, uint child, int shift)
{
    uint index = rank(mixed, child);
    return children + (shift == 0 ? index : index * 4u);
}
Node node_at(uint64_t tree, uint offset)
{
    return Node(tree + uint64_t(offset) * 8ul);
}
// Three numbers of a byte each.
ivec3 unpacked_cell(uint packed)
{
    return ivec3(packed & 255u, packed >> 8 & 255u, packed >> 16 & 255u);
}

// The kind of a column, which is the same for those of one level on one face.
uint kind_of(uint face, int level)
{
    return face | uint(level) << 3;
}
uint kind_face(uint kind)
{
    return kind & 7u;
}
int kind_level(uint kind)
{
    return int(kind >> 3 & 31u);
}
// Turns by quarters, which come with the face that they lead to, as src/ground.rs packs them.
const uint no_face = 0xffffffffu;
ivec2 turned(uint turn, ivec2 way)
{
    ivec4 parts = ivec4(turn & 3u, turn >> 2 & 3u, turn >> 4 & 3u, turn >> 6 & 3u) - 1;
    return ivec2(parts.x * way.x + parts.y * way.y, parts.z * way.x + parts.w * way.y);
}
vec2 turned(uint turn, vec2 way)
{
    ivec4 parts = ivec4(turn & 3u, turn >> 2 & 3u, turn >> 4 & 3u, turn >> 6 & 3u) - 1;
    return vec2(float(parts.x) * way.x + float(parts.y) * way.y,
        float(parts.z) * way.x + float(parts.w) * way.y);
}
// Where a cell beside a face really is, on the one that lies there. Changes nothing for others.
void go_beside(inout uint face, int level, inout ivec3 cell)
{
    int edge = frame.edge >> level;
    // Across a corner, one side comes after the other.
    [[unroll]] for (int i = 0; i < 2; ++i) {
        int axis = cell.x < 0 || cell.x >= edge ? 0 : 2;
        if (cell[axis] >= 0 && cell[axis] < edge) {
            return;
        }
        int side = cell[axis] < 0 ? axis : axis + 1;
        cell[axis] += cell[axis] < 0 ? edge : -edge;
        uint turn = frame.sides[face * 4u + uint(side)];
        cell.xz = turned(turn, 2 * cell.xz + 1 - edge) + edge - 1 >> 1;
        face = turn >> 8;
    }
}

// The address of a loaded column, or zero. O(1) on average.
uint64_t column_at(uint face, int level, ivec2 sector)
{
    uint kind = kind_of(face, level);
    uint slot = (kind * 0x9e3779b1u ^ uint(sector.x) * 0x85ebca77u ^ uint(sector.y) * 0xc2b2ae3du);
    slot ^= slot >> 15;
    [[dont_unroll]] for (;; ++slot) {
        Known known = frame.known.at[slot & frame.known_places - 1u];
        if (known.address == 0ul || known.kind == kind && known.x == sector.x && known.z == sector.y) {
            return known.address;
        }
    }
}
// What a column has instead of trees at heights without any.
const uint air_tree = 0u;
const uint solid_tree = 1u;
// Word offset of the tree of a column's sector at a height, or one of these. O(rows).
uint tree_at(uint64_t column, int height)
{
    Words words = Words(column);
    uint row = words.at[0].x;
    // The first row is lower than anything.
    [[dont_unroll]] while (row > 1u && int(words.at[row + 1u].x) > height) {
        --row;
    }
    return words.at[row + 1u].y;
}

// The smallest stored node around a cell.
struct Place {
    uint64_t tree;           // Zero if the cell lies in no mixed sector: all of that is as `contents`.
    Contents contents;
    uint children;
    int shift;               // Its children are 2^shift cells wide.
};
// Goes down from a node to the smallest one around a cell. O(1).
void descend(inout Place place, ivec3 cell)
{
    [[dont_unroll]] while (place.shift > 2) {
        uint child = child_index(cell, place.shift);
        if (!has_bit(place.contents.mixed, child)) {
            break;
        }
        place.shift -= 2;
        Node node = node_at(place.tree, child_offset(place.contents.mixed, place.children, child, place.shift));
        place.contents = node.contents;
        place.children = node.children;
    }
}
// Around a cell of a column. O(rows).
Place place_in(uint64_t column, ivec3 cell)
{
    uint tree = column == 0ul ? air_tree : tree_at(column, cell.y >> sector_shift);
    Place place = Place(0ul, Contents(uvec2(tree == solid_tree ? ~0u : 0u), uvec2(0u)), 0u, 6);
    if (tree > solid_tree) {
        place.tree = column + uint64_t(tree) * 8ul;
        Node node = Node(place.tree);
        place.contents = node.contents;
        place.children = node.children;
        descend(place, cell);
    }
    return place;
}
// Around a cell of a face or right beside it, which is then put where it really is. What is not
// loaded counts as air. O(rows).
Place find_place(uint face, int level, inout ivec3 cell)
{
    go_beside(face, level, cell);
    return place_in(column_at(face, level, cell.xz >> sector_shift), cell);
}
// Occupancy of the 4x4x4 cells around a cell that is in the node of a place. O(1).
uvec2 leaf_at(Place place, ivec3 cell)
{
    uint child = child_index(cell, place.shift);
    if (!has_bit(place.contents.mixed, child)) {
        return uvec2(has_bit(place.contents.occupied, child) ? ~0u : 0u);
    }
    return Words(place.tree).at[place.children + rank(place.contents.mixed, child)];
}
// Whether a cell of a face or right beside it is solid. As `find_place`.
bool is_solid(uint face, int level, ivec3 cell)
{
    Place place = find_place(face, level, cell);
    return has_bit(leaf_at(place, cell), child_index(cell, 0));
}

// The flat surface whose voxels a leaf holds: points p from the leaf's centre, in
// cells, with dot(normal, p) == distance. The normal's absolute components are the
// shares of exposed voxel faces along each axis; they are all zero without a plane.
struct Plane {
    vec3 normal;
    float distance;
    // On levels that leave out slopes of the ground, how far those are spread around the slopes of
    // the leaf's quarters, along x and z: the standard deviation, in metres for each metre. Zero on
    // others.
    float roughness;
    // How the slopes along x and along z, in cells for each cell, differ between the quarters: `a x
    // + b z + c x z`, where x and z are the side of the middle that a quarter is on, -1 or 1.
    vec3 bend_x;
    vec3 bend_z;
};
const Plane flat_plane = Plane(vec3(0.0), 0.0, 0.0, vec3(0.0), vec3(0.0));
// Its form is that of `Plane` in src/surface.rs.
const uint no_plane = 0x80008000u;
const float plane_normal_scale = 32767.0;
const float rough_normal_scale = 511.0;
const float rough_distance_scale = 64.0;
const float roughness_scale = 512.0;
const float bend_range = 0.5;
bool is_plane(uvec2 stored)
{
    return stored != uvec2(no_plane, 0u);
}
float plane_distance(uvec2 stored)
{
    return (stored.y & 255u) != 0u ? float(int(stored.x << 3) >> 23) / rough_distance_scale
        : uintBitsToFloat(stored.y);
}
Plane read_plane(Words sector, uint offset)
{
    uvec2 stored = sector.at[offset];
    if (!is_plane(stored)) {
        return flat_plane;
    }
    uint roughness = stored.y & 255u;
    bool is_rough = roughness != 0u;
    // The normal is folded onto an octahedron, whose lower half lies outside its upper one.
    vec2 folded = is_rough ? low_and_high(stored.x, 10) / rough_normal_scale
        : low_and_high(stored.x, 16) / plane_normal_scale;
    float y = 1.0 - abs(folded.x) - abs(folded.y);
    if (y < 0.0) {
        folded = (1.0 - abs(folded.yx)) * mix(vec2(-1.0), vec2(1.0), greaterThanEqual(folded, vec2(0.0)));
    }
    vec3 bend_x = vec3(0.0);
    vec3 bend_z = vec3(0.0);
    if (is_rough) {
        float bend_step = bend_range / 7.0 * exp2(-0.5 * float(stored.x >> 29));
        const uvec3 bits = uvec3(20, 16, 12);
        bend_x = bend_step * vec3(ivec3(stored.yyy << bits) >> 28);
        bend_z = bend_step * vec3(ivec3(stored.yyy << bits - 12u) >> 28);
    }
    return Plane(vec3(folded.x, y, folded.y), plane_distance(stored),
        float(roughness) / roughness_scale, bend_x, bend_z);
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
