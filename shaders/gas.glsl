// What galaxies have between the stars that are drawn one by one: gas, dust, and the light of all other
// stars, in voxels. As in src/gas.rs.
//
// Nobody can see how deep a thing goes, only how wide it is. So voxels of gas that are too far away to be told apart are
// joined in the direction away from the camera first: each is `longer` times as long as wide, and points at the camera.
//
// They are in grids that lead almost in that direction as well. Each grid is for the directions that are close to one of the
// three axes and lean aside from it by about as much as the grid does. In a grid, a long box holds the galaxy. It is cut into
// eight, each of these into eight, and so on. Each of all these boxes is a brick of 8x8 voxels in `slabs` layers, which are
// twice as wide and as long as those of the next smaller ones. Bricks are there only where their voxels can be told from those
// of the larger ones.
//
// Everything here is along the edges of a brick: the two across it first, which are along two of the axes, and then the long
// one, which leans. Lengths are in widths of the brick, along the axis for the long edge, and places in it are from 0 to 1
// along each of its edges.
#ifndef GAS_GLSL
#define GAS_GLSL
#include "world.glsl"

// Samples along the short edges of a brick: those at the corners of its voxels, of which bricks next to each other
// share the outer ones.
const int brick_samples = 9;
// Voxels along the long edge. What each holds is the mean along all of its length.
const int slabs = 8;
// How many times as long as wide voxels and bricks are.
const int longer = 8;
const vec3 brick_shape = vec3(1.0, 1.0, float(longer));
// Bricks along each edge of the layers that hold all of them, and how many of these are behind each other: what each has
// itself, and then what is drawn where it goes over into larger ones.
const ivec3 bricks_across = ivec3(64, 32, 32);
// Brick zero stands for none, and then follow the largest ones, `most_roots` of them.
const uint most_bricks = 32768u;
// Steps of 2^-32 metres along the smallest brick, as a power of two.
const int smallest_brick = 31;
const float parsec = 3.0856776e16;

#define gas frame.gas_bricks

struct Brick {
    ivec3 cell;              // Where it is, as so many of its own edges from the corner of its galaxy, modulo 2^32.
    int level;               // It is so many powers of two wider than the smallest ones.
    uint root;               // The place of the largest brick around it, less one.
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
    vec3 eye;                // Where its voxels point, from its corner.
};
// What drawing its voxels takes, for this frame.
struct Drawn {
    // The most there is in it of old stars, young ones, shining hydrogen, and dust. Samples are shares of
    // that.
    vec4 most;
    vec4 blended;            // The same where `blend_gas.comp` has made other ones, that are drawn instead.
    vec3 camera;             // Where the camera is in the brick,
    uint within;             // the brick around it, and which eighth of that it is,
    float width;             // its width in parsecs,
    uint root;               // which one it belongs to,
    float share;             // and how much of it shows instead of the brick around it.
    // Whether it and all around it show, and from bit 8 on one for each eighth of which not all shows everywhere.
    uint state;
    uint parts;              // A bit for each eighth of it that is drawn, as no child shows there, and `is_blended`.
    uint filled;             // A bit for each slab that holds anything, and from bit 8 on for each that is blended.
    uint mark;               // What the blended voxels were made from, as a number.
    uint shown[8];           // The children that show, or zero.
    uint shares[3];          // How much shows where bricks meet, as `share_beside` unpacks it.
    // What rays need of the voxels that are drawn. Where the corner of the brick is from the camera, in widths of voxels.
    vec3 corner;
    vec3 in_layers;          // Where the first of them is in the layers of all bricks.
    mat3 colours;            // The most light of each kind that a ray along the brick meets in a slab, and the most dust.
    float dust;
    vec2 drawn;              // `drawn_share` of the light one voxel away.
};
const uint is_there = 1u;
const uint is_blended = 256u;
// From and up to which voxel all that is drawn is along an edge. O(1).
uvec2 own_part(uint parts, uint edge)
{
    uint lower = edge == 0u ? 0x55u : edge == 1u ? 0x33u : 0x0fu;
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
    uint brick;              // Its number, and from bit 16 on that of its grid.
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
    // How long drawing them takes: the slabs that the rays of a tile go through, and as much as `entering` of them for each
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
uint place_of(uint root, int level, ivec3 cell)
{
    uvec3 mixed = uvec3(cell) * uvec3(0x9e3779b1u, 0x85ebca77u, 0xc2b2ae3du);
    uint all = (mixed.x ^ mixed.y ^ mixed.z) + (root << 8 ^ uint(level)) * 0x27d4eb2fu;
    all = (all ^ all >> 15) * 0x2c1b3c6du;
    return (all ^ all >> 13) % most_places;
}
// The brick of a level in some cell, or zero if there is none. O(1), as half of the places are always free.
uint brick_at(uint root, int level, ivec3 cell)
{
    uint place = place_of(root, level, cell);
    for (uint tries = 0u; tries < most_tries; ++tries) {
        uint index = gas.places[(place + tries) % most_places];
        if (index == 0u
            || gas.bricks[index].cell == cell && gas.bricks[index].level == level && gas.bricks[index].root == root) {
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
// Grids are numbered by how much they lean along the first and then the second axis across them, and then by their axis. So
// many each lean by other amounts, evenly from less than minus one to one step aside for each along the axis.
const uint leans = 4u;
const uint most_grids = 3u * leans * leans;
// O(1).
uint axis_of(uint grid)
{
    return grid / (leans * leans);
}
vec2 lean_of(uint grid)
{
    return (vec2(grid % leans, grid / leans % leans) + 0.5) * (2.0 / float(leans)) - 1.0;
}
// A way along the axes that count for stars as one along those of a grid: the two across it, and then its own.
vec3 turned(vec3 way, uint grid)
{
    uint axis = axis_of(grid);
    return axis == 0u ? way.yzx : axis == 1u ? way.zxy : way;
}
// The same along the edges of its bricks, and the way back to the axes of the grid. O(1).
vec3 leaning(vec3 way, uint grid)
{
    vec3 along = turned(way, grid);
    return vec3(fma(-lean_of(grid), vec2(along.z), along.xy), along.z);
}
vec3 upright(vec3 way, uint grid)
{
    return vec3(fma(lean_of(grid), vec2(way.z), way.xy), way.z);
}
// What has the same product with a way along the edges as a direction has with that way along the axes that count for stars. O(1).
vec3 across(vec3 direction, uint grid)
{
    vec3 along = turned(direction, grid);
    return vec3(along.xy, along.z + dot(lean_of(grid), along.xy));
}
// Where the camera is in a brick: whole edges of it from its corner, and the rest, which is exactly the same for all bricks
// of that size. O(1).
void find_camera(uint root, ivec3 cell, int level, out ivec3 whole, out vec3 rest)
{
    for (int edge = 0; edge < 3; ++edge) {
        uvec4 way = frame.gas_roots[root].corner[edge];
        int first = smallest_brick + level + (edge == 2 ? findLSB(longer) : 0);
        whole[edge] = int(bits_from(way, first)) - cell[edge];
        rest[edge] = float(bits_from(way, first - 24) & 0xffffffu) * exp2(-24.0);
    }
}
vec3 camera_in(uint root, ivec3 cell, int level)
{
    ivec3 whole;
    vec3 rest;
    find_camera(root, cell, level, whole, rest);
    return vec3(whole) + rest;
}
// Where the voxels of a brick should point, from its corner in its widths. That is not quite the camera but the closest of
// some places near it, so that they do not have to be made again for each step of the camera. These places are at most an
// eighth as far apart as the brick is away. So where a voxel begins and ends, it is at most a quarter of its width beside
// the ray through its middle. All bricks beside each other point at the same place. O(1).
vec3 eye_of(uint root, ivec3 cell, int level)
{
    float away = float(longer) * abs(camera_in(root, cell, level).z - 0.5);
    // In widths of its voxels.
    uint apart = 1u << int(clamp(floor(log2(max(away, 1.0))), 1.0, 24.0));
    vec3 eye;
    for (int edge = 0; edge < 3; ++edge) {
        uint camera = bits_from(frame.gas_roots[root].corner[edge], smallest_brick + level - 3);
        uint corner = uint(cell[edge]) * (edge == 2 ? 8u * uint(longer) : 8u);
        eye[edge] = 0.125 * float(int((camera + apart / 2u & ~(apart - 1u)) - corner));
    }
    return eye;
}
// How far a voxel through some place goes aside for each step along the brick, both in its widths. No ray goes as far aside
// as the most of that. O(1).
vec2 slope_at(vec3 eye, vec3 place)
{
    float deep = place.z - eye.z;
    deep = deep < 0.0 ? min(deep, -1e-6) : max(deep, 1e-6);
    return clamp((place.xy - eye.xy) / deep, -1.0, 1.0);
}
// How far aside rays go at most in a grid for each step along it. All rays in an area of the image are in the grid that the
// one in the middle of it is closest to, and those in its corners are 24 pixels from that. O(1).
float steepest()
{
    float beside = min(24.0 * frame.pixel, 0.25);
    return 1.0 / float(leans) + 2.0 * beside / (1.0 - beside);
}
// How much further aside there are bricks, so that all are there that any ray meets, and those beside these.
const float beyond = 0.0625;
// How far aside for each step along the grid a box is from the camera, in the direction in which that is the least. O(1).
float aside_of(vec3 low, vec3 high)
{
    vec2 aside = max(max(low.xy, -high.xy), 0.0);
    return max(aside.x, aside.y) / max(max(abs(low.z), abs(high.z)), 1e-6);
}
// Whether there is a brick at a place, and its galaxy is still the one that it was made for. O(1).
bool is_alive(uint index)
{
    uint life = gas.bricks[index].life;
    return index != 0u && index < most_bricks && life != 0u && life == frame.gas_roots[gas.bricks[index].root].life;
}
// How much an eighth of a brick needs a child, with what `needs` has for it: more than one if its voxels look
// wider than `finest` pixels, and if what is lost otherwise can be seen. O(1).
const float finest = 1.5;
float child_need(float need, uint number, vec3 camera, uint grid)
{
    vec3 low = brick_shape * (0.5 * vec3(eighth(number)) - camera);
    vec3 high = low + 0.5 * brick_shape;
    // None is ever drawn where all rays are closer to another grid.
    if (aside_of(low, high) > steepest() + beyond) {
        return 0.0;
    }
    vec3 away = max(max(low, -high), 0.0);
    // Rays go at least that far aside from the axis.
    vec2 aside = max(abs(lean_of(grid)) - 1.0 / float(leans), 0.0);
    float wide = 0.125 / (frame.pixel * max(length(vec4(away, length(aside) * away.z)), 1e-6));
    return min(wide / finest, need);
}
// How much the child shows instead of the brick itself, from 0 to 1. It changes evenly with the place of the
// camera, so no brick appears or goes all at once. O(1).
const float blending = 1.25;
float child_share(float need, uint number, vec3 camera, uint grid)
{
    return smoothstep(1.0, blending, child_need(need, number, camera, grid));
}

layout(set = 0, binding = 7, rgba8) uniform writeonly image2DArray written_bricks;
layout(set = 0, binding = 8) uniform sampler2DArray brick_layers;
// The first sample of a brick, in the first of its layers. O(1).
ivec3 brick_place(uint index)
{
    // Powers of two, so that this takes no division.
    uvec3 across = uvec3(bricks_across);
    return ivec3(brick_samples, brick_samples, slabs)
        * ivec3(index % across.x, index / across.x % across.y, index / (across.x * across.y));
}
// How far it is from one voxel to the next there. O(1).
const vec2 voxel_in_layers = 1.0 / vec2(brick_samples * bricks_across.xy);
vec3 first_in_layers(uint index)
{
    vec3 place = vec3(brick_place(index));
    return vec3((place.xy + 0.5) * voxel_in_layers, place.z);
}
// What a slab holds at a place across the brick, in voxels, as shares of the most there is in the brick. Dust is in the
// fourth part, which has fewer dark steps: beside a dense cloud, a little dust does not show, while faint stars do beside
// the bright middle of a galaxy. O(1).
vec4 samples_at(vec3 in_layers, vec2 place, int slab)
{
    return textureLod(brick_layers, vec3(fma(place, voxel_in_layers, in_layers.xy), in_layers.z + float(slab)), 0.0);
}
// The same for a line of sight through any place in the brick, which it meets the middle of the slab at. O(1).
vec4 samples_along(uint index, vec3 eye, vec3 place)
{
    int slab = clamp(int(place.z * float(slabs)), 0, slabs - 1);
    vec3 at = brick_shape * place;
    float further = float(longer) * (float(slab) + 0.5) / float(slabs) - at.z;
    return samples_at(first_in_layers(index), clamp(8.0 * (at.xy + slope_at(eye, at) * further), 0.0, 8.0), slab);
}

// How much of a brick shows is not the same everywhere: at the faces along it, and at the edges between these, no more than
// of any other brick of its size there. So bricks go over into the larger ones around them, and nothing shows where they
// end. How deep they begin and end does not show anyway.
//
// The nine cells beside each other with a brick in the middle, as steps along both axes across it. O(1).
const int cells_beside = 9;
ivec2 step_to(int number)
{
    return ivec2(number % 3, number / 3) - 1;
}
int cell_number(ivec2 step)
{
    return (step.y + 1) * 3 + step.x + 1;
}
// How much of a brick shows in its middle, or where it meets those on some sides. O(1).
float share_beside(uint index, ivec2 step)
{
    int number = cell_number(step);
    return float(gas.drawn[index].shares[number / 4] >> 8 * (number % 4) & 255u) / 255.0;
}
#endif
