// What voxels of a galaxy hold: old stars, young stars, shining hydrogen, and dust. Lengths are in parsecs,
// along the galaxy's axes from its middle.
#ifndef CONTENTS_GLSL
#define CONTENTS_GLSL
#include "galaxy.glsl"

layout(set = 0, binding = 15) uniform sampler3D wisps;
// The cube is so wide for the largest clouds. For the smallest ones of a cube, there is one that is
// `wisps_split` times smaller.
const float wisps_width = 1600.0;
const float wisps_split = 32.0;
const float wisps_texels = 128.0;
const float wisps_largest = 4.0;
const float wisps_gain = 0.73;
// The mean square of the numbers in each level of the cube.
const float wisps_squares[8] = float[](1.0, 0.916, 0.835, 0.741, 0.606, 0.423, 0.138, 0.0);
// By how much of the width of a cube the swirls of a larger one move everything in it.
const float wisps_moved = 0.35;
// Clouds that are smaller than that are none of the map or of the swirls, in a disc as thick as around the sun.
const float wisps_begin = 30.0;
// How much more or less gas there is in clouds of that size, as a power of e.
const float unevenness = 1.4;
// Stars are born where most gas is, and young ones have not gone far from there. So this much of their
// light is from as many times more of them as there is more gas.
const float clumped = 0.7;

// The clouds of one cube: how large its largest ones are, as a binary logarithm of parsecs, and how much more
// or less gas there is in all of them, as a power of e. O(1).
vec2 clouds_of(uint galaxy, int size)
{
    float cloud = log2(wisps_width / wisps_largest) - float(size) * log2(wisps_split);
    float smaller = log2(wisps_begin * frame.galaxies[galaxy].thickness) - cloud;
    // The smallest clouds of the largest cube come in first.
    float share = clamp(1.0 + smaller / log2(wisps_split), 0.0, 1.0);
    return vec2(cloud, share * unevenness * exp2(log2(wisps_gain) * max(smaller, 0.0)));
}
// The level of a cube with voxels that are so wide, as a binary logarithm of parsecs.
float cube_level(float cloud, float finest)
{
    return max(finest - cloud + log2(wisps_texels / wisps_largest), 0.0);
}
float squares_at(float level)
{
    int whole = min(int(level), 6);
    return mix(wisps_squares[whole], wisps_squares[whole + 1], min(level - float(whole), 1.0));
}
// The mean square of the power of e by which clouds that are too small for a voxel make what is in it
// uneven. O(sizes).
float hidden_clouds(uint galaxy, float wide)
{
    float finest = log2(wide);
    float sum = 0.0;
    for (int i = 0; i < wisps_sizes; ++i) {
        vec2 clouds = clouds_of(galaxy, i);
        sum += clouds.y * clouds.y * (1.0 - squares_at(cube_level(clouds.x, finest)));
    }
    return sum;
}
// How many times as much gas as the mean there is at a place in the galaxy around the camera or in another
// one, in voxels that are so wide. `way` leads there from the camera. O(sizes).
float uneven_gas(uint galaxy, vec3 place, vec3 way, float wide)
{
    float finest = log2(wide);
    vec3 turned = swirls_turn * (galaxy == frame.host ? way : place);
    vec2 sum = vec2(0.0);
    vec3 moved = vec3(0.0);
    float width = wisps_width;
    for (int i = 0; i < wisps_sizes; ++i) {
        vec2 clouds = clouds_of(galaxy, i);
        if (clouds.x < finest) {
            break;
        }
        float level = cube_level(clouds.x, finest);
        vec3 from = galaxy == frame.host ? frame.wisps[i] : vec3(0.0);
        vec4 texel = textureLod(wisps, from + turned / width + moved, level);
        sum += vec2(clouds.y * texel.w, clouds.y * clouds.y * squares_at(level));
        moved = wisps_moved * texel.xyz;
        width /= wisps_split;
    }
    return exp(sum.x - 0.5 * sum.y);
}
// How many times as much hydrogen as the mean shines where there is so many times as much gas. The light of
// hot stars does not get into dense clouds, and where there is little gas, little shines. So it is the
// skin of clouds that does. O(1).
float shining(float more)
{
    return 1.2 * more * more * exp(1.5 * (1.0 - more));
}
// The mean of that where hidden clouds make the gas uneven, by three samples of them. O(1).
float shining(float more, float hidden)
{
    more *= exp(-0.5 * hidden);
    float further = exp(sqrt(3.0 * hidden));
    return (4.0 * shining(more) + shining(more * further) + shining(more / further)) / 6.0;
}
// The mean of a voxel that is so wide along the disc and so high around a place: old stars, young ones, and shining
// hydrogen relative to around the sun, and how much light dust takes away for each parsec. `hidden` is from
// `hidden_clouds`. O(sizes).
vec4 contents_at(uint galaxy, vec3 place, vec3 way, float wide, float high, float hidden)
{
    float bounds = frame.galaxies[galaxy].bounds;
    // Nothing ends all at once.
    float inside = 1.0 - smoothstep(0.7, 1.0, length(place) / bounds);
    if (inside == 0.0) {
        return vec4(0.0);
    }
    vec4 all = vec4(round_stars(galaxy, place, wide), 0.0, 0.0, 0.0);
    vec2 middle = middle_at(galaxy, place.xy);
    float level = (place.z - middle.x) / middle.y;
    float rise = 0.5 * high / middle.y;
    if (frame.galaxies[galaxy].reach == 0.0 || abs(level) - rise > 8.0 * thick_height) {
        return inside * all;
    }
    vec4 from = moved(galaxy, place, wide);
    float moved_level = level + (from.z - place.z) / middle.y;
    vec4 columns = columns_at(galaxy, from.xy, vec2(wide, 0.0), vec2(0.0, wide)) / middle.y;
    vec3 layers = layers_between(thin_heights, moved_level - rise, moved_level + rise);
    vec2 old = layers_between(vec3(thin_heights.x, thick_height, 1.0), level - rise, level + rise).xy;
    all += vec4(columns.x * dot(old_shares, old),
        columns.y * layers.y, columns.w * layers.z,
        from.w * dust_between(columns.z, moved_level - rise, moved_level + rise));
    if (all.w > 1e-8) {
        float more = uneven_gas(galaxy, place, way, wide);
        all.yzw *= vec3(mix(1.0, more, clumped), shining(more, hidden), more);
    }
    return inside * all;
}
#endif
