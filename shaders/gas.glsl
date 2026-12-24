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
// Bricks along each edge of the image that holds all of them.
const ivec3 bricks_across = ivec3(64, 32, 32);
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
    uint needed_within[8];   // The same for a child of the child, as bits of a float.
};
// What drawing its voxels takes.
struct Drawn {
    // The most there is in it of old stars, young ones, shining hydrogen, and dust. Samples are shares of
    // that.
    vec4 most;
    // For this frame: the same of the brick around it,
    vec4 most_around;
    vec3 camera;             // where the camera is, in widths of the brick from its corner,
    uint within;             // the brick around it, which eighth of that it is, and how much of it shows,
    float width;             // its width in parsecs,
    uint galaxy;             // and which one it belongs to.
    uint unused[2];          // Two of them fit into a line of the cache.
};
// What finding the bricks on a ray takes, for this frame.
struct GasNode {
    vec3 camera;             // Where the camera is, in widths of the brick from its corner.
    uint shown[8];           // The children that show, each with `is_whole` if none of its own do, or zero.
};
const uint most_requests = 2048u;
layout(buffer_reference, scalar, buffer_reference_align = 8) buffer Gas {
    uvec3 groups;            // The dispatch that makes bricks.
    uint new_count;          // Of these, so many are new, and take the places in `free` from here on:
    uint free_count;
    uint request_count;
    uint stale_count;
    // How many times as much as usual has to be lost without a brick before it is made.
    float strictness;
    uint drawn_count;        // Pieces in front of all tiles of the image, which drawing takes time for.
    uint changed_count;      // Bricks that are needed more or less than for the last image,
    uint is_unfinished;      // and whether the next image of the same view would differ from this one.
    // The tiles that show any sky, the light of all of them in steps of 1/256, and the mean of that for the last
    // image in which there were any.
    uint shown_count;
    uint shown_light;
    float mean_light;
    uint requests[most_requests];
    uint stale[most_requests];
    uint free[most_bricks];
    Brick bricks[most_bricks];
    Drawn drawn[most_bricks];
    GasNode nodes[most_bricks];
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
// Numbers of bricks have 17 bits. With this one, all of a brick is meant,
const uint is_whole = 1u << 31;
// and otherwise the eighth whose number is in the next three.
uint brick_of(uint packed)
{
    return packed & 0x1ffffu;
}
uint number_of(uint packed)
{
    return packed >> 17 & 7u;
}
// What a node knows of the brick around it: which that is, which eighth of it the node's brick is, and how much
// this one shows instead, from 0 to 1. O(1).
uint packed_within(uint brick, uint number, float share)
{
    return brick | number << 17 | uint(share * 4095.0 + 0.5) << 20;
}
float share_of(uint within)
{
    return float(within >> 20) / 4095.0;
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
// Where the camera is in a brick, in widths of it from its corner. O(1).
vec3 camera_in(uint galaxy, ivec3 cell, int level)
{
    vec3 place;
    for (int axis = 0; axis < 3; ++axis) {
        uvec4 way = frame.galaxies[galaxy].corner[axis];
        int first = smallest_brick + level;
        int whole = int(bits_from(way, first)) - cell[axis];
        place[axis] = float(whole) + float(bits_from(way, first - 24) & 0xffffffu) * exp2(-24.0);
    }
    return place;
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
const float blending = 1.5;
float child_share(float need, uint number, vec3 camera)
{
    return smoothstep(1.0, blending, child_need(need, number, camera));
}

layout(set = 0, binding = 7, rgba8) uniform writeonly image3D written_bricks;
layout(set = 0, binding = 8) uniform sampler3D brick_samples_image;
// The first sample of a brick in the image. O(1).
ivec3 brick_place(uint index)
{
    int number = int(index);
    return brick_samples * ivec3(number % bricks_across.x, number / bricks_across.x % bricks_across.y,
        number / (bricks_across.x * bricks_across.y));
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
#endif
