// What galaxies have between the stars that are drawn one by one: gas, dust, and the light of all other
// stars, in voxels. As in src/gas.rs.
//
// A galaxy is a cube of voxels, along the axes that count for stars, which is cut into eight, each of these
// into eight, and so on. Each of all these cubes is a brick of 8x8x8 voxels, which are twice as wide as those
// of the next smaller ones. The smallest are as wide as those of the ground. Bricks are there only where
// their voxels can be told from those of the larger ones.
#ifndef GAS_GLSL
#define GAS_GLSL
#include "world.glsl"

// Samples along each edge of a brick: those at the corners of its voxels, of which bricks next to each other
// share the outer ones.
const int brick_samples = 9;
// Bricks along each edge of the image that holds all of them: what each has itself, and then what is drawn where it goes over
// into larger ones.
const ivec3 bricks_across = ivec3(64, 32, 64);
// Brick zero stands for none, and then follow the largest one of each galaxy.
const uint most_bricks = 65536u;
// Steps of 2^-32 metres along the smallest brick, as a power of two.
const int smallest_brick = 31;
const float parsec = 3.0856776e16;
// Half of the way between two corners of an eighth of a brick, in widths of the brick.
const float eighth_radius = 0.4331;

#define gas frame.gas_bricks

struct Brick {
    ivec3 cell;              // Where it is, in its own widths from the corner of its galaxy, modulo 2^32.
    int level;               // It is so many powers of two wider than the smallest ones.
    uint galaxy;             // The place of its largest brick, less one.
    uint life;               // That of its galaxy when it was made,
    uint version;            // and what the galaxy looked like.
    uint parent;             // The brick that it is an eighth of.
    uint is_wanted;          // Whether that still needs it.
    uint children[8];        // Those of each eighth, or zero.
    // For each eighth, what is lost at most without a child: light, and how much dust takes away.
    float light_lost[8];
    float dust_lost[8];
    // The light of a voxel and how much its dust takes away, times the mean square of what clouds that are too
    // small for it change of that.
    float light_hidden[8];
    float dust_hidden[8];
    // How many times as much as can just be seen that is, from where the camera is.
    float needs[8];
    uint needed_within[8];   // The same for children of the child and of those beside it, as bits of a float.
};
// What drawing its voxels takes, for this frame.
struct Drawn {
    // The most there is in it of old stars, young ones, shining hydrogen, and dust. Samples are shares of
    // that.
    vec4 most;
    vec4 blended;            // The same where `blend_gas.comp` has made other ones, that are drawn instead.
    vec3 camera;             // Where the camera is, in widths of the brick from its corner,
    uint within;             // the brick around it, and which eighth of that it is,
    float width;             // its width in parsecs,
    uint galaxy;             // which one it belongs to,
    float share;             // and how much of it shows instead of the brick around it.
    // Whether it and all around it show, and from bit 8 on one for each eighth of which not all shows everywhere.
    uint state;
    uint parts;              // A bit for each eighth of it that is drawn, as no child shows there, and `is_blended`.
    uint mark;               // What the blended voxels were made from, as a number.
    uint shown[8];           // The children that show, or zero.
    uint shares[7];          // How much shows where bricks meet, as `share_beside` unpacks it.
    // What rays need of the voxels that are drawn. Where the corner of the brick is from the camera, in voxels along the three
    // axes and along these again, so that those from any one on are beside each other.
    float corner[6];
    vec3 camera_in_image;    // Where the camera is in the image of all bricks.
    mat3 colours;            // The most light of each kind that a ray meets for each voxel it goes through, and the most dust,
    float dust;              // both in parts of `whole`.
    vec2 drawn;              // `drawn_share` of the light one voxel away.
};
// Rays add up what they meet in whole numbers of so many in one, and no voxel adds more than that much. Nothing gets through
// so much dust, and so much light is as white as any.
const float whole = 65536.0;
const float most_in_voxel = 100.0;
const uint is_there = 1u;
const uint is_blended = 256u;
// From and up to which layer of voxels all that is drawn is along an axis. O(1).
uvec2 own_part(uint parts, uint axis)
{
    uint lower = axis == 0u ? 0x55u : axis == 1u ? 0x33u : 0x0fu;
    return uvec2((parts & lower) != 0u ? 0u : 4u, (parts & 0xffu & ~lower) != 0u ? 8u : 4u);
}
const uint most_requests = 2048u;
const uint most_places = 2u * most_bricks;
// Half of the places are free, so one of so many beside each other is.
const uint most_tries = 1024u;
// The image is divided into eight by eight cells, each with a list of the bricks that may be in front of it.
const uint cells = 64u;
const uint most_in_cell = 16384u;
// More bricks than that cannot be drawn in one area.
const uint most_in_area = 1536u;
struct InCell {
    uint brick;
    uint first;              // The pixels that it is within: from which column and row on, 16 bits each,
    uint last;               // and up to which.
};
// A shader that only reads what is drawn of bricks may say `readonly` here, which lets it read faster.
#ifndef drawn_access
#define drawn_access
#endif
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer Gas {
    uvec3 groups;            // The dispatch that makes bricks.
    uint new_count;          // Of these, so many are new, and take the places in `free` from here on:
    uint free_count;
    uint request_count;
    uint stale_count;
    // How many times as much as usual has to be lost without a brick before it is made.
    float strictness;
    // How long drawing them takes: the layers that rays go through, 32 rays at once, and as much as ten of them for each
    // time that they enter a brick.
    uint drawn_count;
    uint changed_count;      // Bricks that are needed more or less than for the last image,
    uint is_unfinished;      // and whether the next image of the same view would differ from this one.
    // The tiles that show any sky, the light of all of them in steps of 1/256, and the mean of that for the last
    // image in which there were any.
    uint shown_count;
    uint shown_light;
    float mean_light;
    uint most_found;         // The most bricks that are in front of any area of the image.
    uint in_cell[cells];     // Bricks that may be in front of each cell of the image.
    uint requests[most_requests];
    uint stale[most_requests];
    uint free[most_bricks];
    Brick bricks[most_bricks];
    drawn_access Drawn drawn[most_bricks];
    // The number of each brick at the first free entry from the one that `place_of` gives on.
    uint places[most_places];
    InCell cell_bricks[cells * most_in_cell];
};

// The eighth of a brick with some number, as steps along each axis. O(1).
uvec3 eighth(uint number)
{
    return uvec3(number & 1u, number >> 1 & 1u, number >> 2);
}
uint eighth_number(uvec3 step)
{
    return step.x | step.y << 1 | step.z << 2;
}
// Numbers of bricks have 17 bits, and that of an eighth is in the next three. O(1).
uint brick_of(uint packed)
{
    return packed & 0x1ffffu;
}
uint number_of(uint packed)
{
    return packed >> 17 & 7u;
}
// Where `places` may have a brick. O(1).
uint place_of(uint galaxy, int level, ivec3 cell)
{
    uvec3 mixed = uvec3(cell) * uvec3(0x9e3779b1u, 0x85ebca77u, 0xc2b2ae3du);
    uint all = (mixed.x ^ mixed.y ^ mixed.z) + (galaxy << 8 ^ uint(level)) * 0x27d4eb2fu;
    all = (all ^ all >> 15) * 0x2c1b3c6du;
    return (all ^ all >> 13) % most_places;
}
// The brick of a level in some cell, or zero if there is none. O(1), as half of the places are always free.
uint brick_at(uint galaxy, int level, ivec3 cell)
{
    uint place = place_of(galaxy, level, cell);
    for (uint tries = 0u; tries < most_tries; ++tries) {
        uint index = gas.places[(place + tries) % most_places];
        if (index == 0u
            || gas.bricks[index].cell == cell && gas.bricks[index].level == level && gas.bricks[index].galaxy == galaxy) {
            return index;
        }
    }
    return 0u;
}
// How many parsecs wide bricks of a level are. O(1).
float brick_width(int level)
{
    return exp2(float(level) - 1.0) / parsec;
}
// 32 bits of a number of 128 bits, from some bit on. O(1).
uint bits_from(uvec4 number, int first)
{
    int word = first >> 5;
    int bit = first & 31;
    uint low = word > 3 ? uint(int(number.w) >> 31) : number[min(word, 3)];
    if (bit == 0) {
        return low;
    }
    uint high = word > 2 ? uint(int(number.w) >> 31) : number[min(word + 1, 3)];
    return low >> bit | high << 32 - bit;
}
// Where the camera is in a brick, in widths of it from its corner: whole ones, and the rest, which is exactly the same for
// all bricks of that size. O(1).
void find_camera(uint galaxy, ivec3 cell, int level, out ivec3 whole, out vec3 rest)
{
    for (int axis = 0; axis < 3; ++axis) {
        uvec4 way = frame.galaxies[galaxy].corner[axis];
        int first = smallest_brick + level;
        whole[axis] = int(bits_from(way, first)) - cell[axis];
        rest[axis] = float(bits_from(way, first - 24) & 0xffffffu) * exp2(-24.0);
    }
}
vec3 camera_in(uint galaxy, ivec3 cell, int level)
{
    ivec3 whole;
    vec3 rest;
    find_camera(galaxy, cell, level, whole, rest);
    return vec3(whole) + rest;
}
// Whether there is a brick at a place, and its galaxy is still the one that it was made for. O(1).
bool is_alive(uint index)
{
    uint life = gas.bricks[index].life;
    return index != 0u && index < most_bricks && life != 0u && life == frame.gas_roots[gas.bricks[index].galaxy].life;
}
// How much an eighth of a brick needs a child, with what `needs` has for it: more than one if its voxels look
// wider than `finest` pixels, and if what is lost otherwise can be seen. O(1).
const float finest = 1.5;
float child_need(float need, uint number, vec3 camera)
{
    vec3 aside = max(abs(camera - 0.5 * vec3(eighth(number)) - 0.25) - 0.25, 0.0);
    float wide = 0.125 / (frame.pixel * max(length(aside), 1e-6));
    return min(wide / finest, need);
}
// How much the child shows instead of the brick itself, from 0 to 1. It changes evenly with the place of the
// camera, so no brick appears or goes all at once. O(1).
const float blending = 1.25;
float child_share(float need, uint number, vec3 camera)
{
    return smoothstep(1.0, blending, child_need(need, number, camera));
}

layout(set = 0, binding = 7, rgba8) uniform writeonly image3D written_bricks;
layout(set = 0, binding = 8) uniform sampler3D brick_samples_image;
// Where a brick is among the others in the image. O(1).
ivec3 number_place(uint index)
{
    // Powers of two, so that this takes no division.
    uvec3 across = uvec3(bricks_across);
    return ivec3(index % across.x, index / across.x % across.y, index / (across.x * across.y));
}
// And its first sample. O(1).
ivec3 brick_place(uint index)
{
    return brick_samples * number_place(index);
}
// The width of a brick in that image, and where a place in one is, in widths of the brick from its corner. O(1).
const vec3 across_samples = 8.0 / vec3(brick_samples * bricks_across);
vec3 place_in_samples(uint index, vec3 place)
{
    return (vec3(brick_place(index)) + 0.5) / vec3(brick_samples * bricks_across) + place * across_samples;
}
// Shares of the most there is in the brick. Dust is in the fourth part, which has fewer dark steps: beside a dense
// cloud, a little dust does not show, while faint stars do beside the bright middle of a galaxy. O(1).
vec4 samples_at(vec3 place)
{
    return textureLod(brick_samples_image, place, 0.0);
}

// How much of a brick shows is not the same everywhere: at its faces, edges, and corners, no more than of any other
// brick of its size there. So bricks go over into the larger ones around them, and nothing shows where they end.
//
// All 27 cells around a brick with itself in the middle, as steps along each axis. O(1).
const int cells_around = 27;
ivec3 step_to(int number)
{
    return ivec3(number % 3, number / 3 % 3, number / 9) - 1;
}
int cell_number(ivec3 step)
{
    return (step.z + 1) * 9 + (step.y + 1) * 3 + step.x + 1;
}
// How much of a brick shows in its middle, or where it meets those on some sides. O(1).
float share_beside(uint index, ivec3 step)
{
    int number = cell_number(step);
    return float(gas.drawn[index].shares[number / 4] >> 8 * (number % 4) & 255u) / 255.0;
}
#endif
