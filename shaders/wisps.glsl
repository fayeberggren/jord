// The dust and the shining hydrogen of the galaxy around the camera, in clouds of any size down to that
// of a pixel, as in src/wisps.rs. Lengths are in parsecs, along the galaxy's axes from its middle.
#ifndef WISPS_GLSL
#define WISPS_GLSL
#include "galaxy.glsl"

// What lines of sight through the middles of squares of 4 pixels meet in the galaxy around the camera.
// Each of the first layers is for a part of the way: how many old stars, young ones, and how much
// shining hydrogen there is along it, relative to around the sun, times its length, and how much light
// its dust takes away. Then follow two layers with how far away most of these clouds are, and one with the
// light of all other galaxies, and with how much there is of clouds in the part that has most of them.
const int part_count = 8;
const int part_layers = part_count + part_count / 4 + 1;
layout(set = 0, binding = 13, rgba16f) uniform writeonly image2DArray written_parts;
layout(set = 0, binding = 14) uniform sampler2DArray parts;
// The first part ends that far away, and each further one so many times as far, but for the last one.
const float first_part = 25.0;
const float part_growth = 2.2;
// The image has all but light in units of a thousand, which numbers of 16 bits have room for.
const float part_unit = 1e-3;
// How much of the clouds can be seen that a part of a way leads through: the light that dust takes away,
// and that of young stars and of hydrogen. O(1).
float clouds_of(vec4 all)
{
    return all.w + 0.3 * (all.y + all.z);
}
// Which part a distance is in. O(1).
int part_at(float away)
{
    return clamp(int(floor(log2(away / first_part) / log2(part_growth))) + 1, 0, part_count - 1);
}
// How far away a part ends. O(1).
float part_end(int part)
{
    return part == part_count - 1 ? 1e30 : first_part * pow(part_growth, float(part));
}

layout(set = 0, binding = 15) uniform sampler3D wisps;
// The cube is so wide for the largest clouds. For the smallest ones of a cube, there is one that is
// `wisps_split` times smaller.
const float wisps_width = 1600.0;
const float wisps_split = 32.0;
const float wisps_texels = 128.0;
const float wisps_largest = 4.0;
const float wisps_gain = 0.73;
// By how much of the width of a cube the swirls of a larger one move everything in it.
const float wisps_moved = 0.35;
// Clouds that are smaller than the first number, or the second one times how far away they are, are none
// of the map or of the swirls.
const vec2 wisps_begin = vec2(30.0, 0.04);
// How much more or less gas there is in clouds of that size, as a power of e.
const float unevenness = 0.75;

// The axes of slices through a galaxy with a disc, on which everything is looked up: every direction is
// less than 38 degrees from one of them.
const vec3 slice_axes[6] = vec3[](vec3(0.0, 0.0, 1.0), vec3(0.894427, 0.0, 0.447214),
    vec3(0.276393, 0.850651, 0.447214), vec3(-0.723607, 0.525731, 0.447214),
    vec3(-0.723607, -0.525731, 0.447214), vec3(0.276393, -0.850651, 0.447214));
// Between two of them, a ray changes over from one to the other, while the cosine of its angle to the
// second one is by less than that smaller.
const float slice_change = 0.04;
// How much a ray has of the slices at right angles to each axis. O(1).
float[6] slice_shares(vec3 direction)
{
    float shares[6];
    float most = 0.0;
    for (int i = 0; i < 6; ++i) {
        shares[i] = abs(dot(direction, slice_axes[i]));
        most = max(most, shares[i]);
    }
    float sum = 0.0;
    for (int i = 0; i < 6; ++i) {
        shares[i] = max(shares[i] - most + slice_change, 0.0);
        sum += shares[i];
    }
    for (int i = 0; i < 6; ++i) {
        shares[i] /= sum;
    }
    return shares;
}

// How much more or less gas than the mean there is at a place, as a power of e, and the mean square of
// that. `way` leads there from the camera, along the axes of the cubes. Both sizes are binary logarithms:
// that from which on clouds are in here, and that of the smallest ones to be seen. O(sizes).
vec2 wisps_at(vec3 way, float largest, float finest)
{
    vec2 sum = vec2(0.0);
    vec3 moved = vec3(0.0);
    float width = wisps_width;
    float cloud = log2(wisps_width / wisps_largest);
    for (int i = 0; i < wisps_sizes && cloud >= finest; ++i) {
        // Between two levels, twice as many texels would be read for the same picture.
        float level = floor(max(finest - cloud + log2(wisps_texels / wisps_largest), 0.0) + 0.5);
        vec4 texel = textureLod(wisps, frame.wisps[i] + way / width + moved, level);
        // The smallest clouds of the cube come in first.
        float smaller = largest - cloud;
        float share = clamp(1.0 + smaller / log2(wisps_split), 0.0, 1.0);
        float strength = share * unevenness * exp2(log2(wisps_gain) * max(smaller, 0.0));
        sum += vec2(strength * texel.w, strength * strength);
        moved = wisps_moved * texel.xyz;
        width /= wisps_split;
        cloud -= log2(wisps_split);
    }
    return sum;
}

// Clouds make no difference that can be seen if less than that is left of how much there is of them, times
// how bright the encoded light around them is.
const float least_clouds = 0.007;
// A line of sight through the galaxy around the camera.
struct Sightline {
    vec2 place;       // In the image, from 0 to 1.
    vec3 direction;   // Along the axes of the galaxy,
    vec3 turned;      // and along those of the cube.
    float shares[6];
};
// Through a place in the image, in the direction `ray`. O(1).
Sightline sightline(vec2 pixel, vec3 ray)
{
    uint host = frame.host;
    vec3 direction = vec3(dot(ray, frame.galaxies[host].axes[0]),
        dot(ray, frame.galaxies[host].axes[1]), dot(ray, frame.galaxies[host].axes[2]));
    vec2 size = 4.0 * vec2(textureSize(parts, 0).xy);
    return Sightline(pixel / size, direction, swirls_turn * direction, slice_shares(direction));
}
// What there is in a part of the way, as in the image of all parts. O(1).
vec4 part_of(Sightline sight, int part)
{
    return textureLod(parts, vec3(sight.place, part), 0.0);
}
// How many times as much gas as the mean a line of sight meets in a part of its way, which has `all`, of
// which only the share `seen` counts. That is looked up on slices with fixed places, close to where
// most clouds are. O(slices * sizes).
float gathered(Sightline sight, int part, vec4 all, float seen)
{
    float clouds = clouds_of(all);
    float shown = smoothstep(1.0, 3.0, seen * clouds / least_clouds);
    if (shown == 0.0) {
        return 1.0;
    }
    float away = textureLod(parts, vec3(sight.place, part_count + part / 4), 0.0)[part % 4];
    away = max(away / (part_unit * clouds), 1.0);
    const float apart = 0.35;
    float largest = log2(max(wisps_begin.x * frame.galaxies[frame.host].thickness, wisps_begin.y * away));
    float finest = log2(frame.pixel * away);
    // Of slices so far apart, and of those twice as far, the ones on both sides count.
    float wanted = log2(apart * away);
    float spacing = exp2(floor(wanted));
    float later = fract(wanted);
    vec2 sum = vec2(0.0);
    float squares = 0.0;
    for (int i = 0; i < 6; ++i) {
        if (sight.shares[i] == 0.0) {
            continue;
        }
        float slope = dot(sight.direction, slice_axes[i]) / spacing;
        float base = dot(frame.galaxies[frame.host].camera, slice_axes[i]) / spacing;
        float height = base + slope * away;
        float first = floor(height);
        float at = height - first;
        bool is_even = fract(0.5 * first) == 0.0;
        // One of those that are further apart is none of the closer ones.
        float wide_at = 0.5 * (is_even ? at : 1.0 + at);
        vec3 weights = mix(vec3(1.0 - at, at, 0.0), is_even ? vec3(1.0 - wide_at, 0.0, wide_at)
            : vec3(0.0, wide_at, 1.0 - wide_at), later);
        vec3 heights = first + vec3(0.0, 1.0, is_even ? 2.0 : -1.0);
        for (int j = 0; j < 3; ++j) {
            // What counts little is left out.
            float weight = sight.shares[i] * max(weights[j] - 0.2, 0.0);
            if (weight > 0.0) {
                vec3 way = (heights[j] - base) / slope * sight.turned;
                sum += vec2(weight, weight * weight) * wisps_at(way, largest, finest);
                squares += weight * weight;
            }
        }
    }
    // Several slices together are as uneven as one.
    sum /= vec2(sqrt(squares), squares);
    return mix(1.0, exp(sum.x - 0.5 * sum.y), shown);
}
// How much of the light that begins in a part of the way gets out of it, if all of its dust takes away so
// much. O(1).
vec3 mean_left(vec3 taken)
{
    return (1.0 - exp(-taken)) / max(taken, 1e-5);
}
// How many times as much hydrogen as the mean shines where there is so many times as much gas. The light of
// hot stars does not get into dense clouds, and where there is little gas, little shines. So it is the
// skin of clouds that does. O(1).
float shining(float more)
{
    return 1.2 * more * more * exp(1.5 * (1.0 - more));
}
// Stars are born where most gas is, and young ones have not gone far from there. So this much of their
// light is from as many times more of them as there is more gas.
const float clumped = 0.7;
// How many times as much light a pixel gets as it would if all gas were spread evenly, which then shows
// `light`. O(parts).
vec3 light_with_wisps(vec2 pixel, vec3 ray, vec3 light_shown)
{
    uint host = frame.host;
    if (host >= frame.galaxy_count || frame.galaxies[host].reach == 0.0) {
        return vec3(1.0);
    }
    Sightline sight = sightline(pixel, ray);
    vec4 others = part_of(sight, part_layers - 1);
    float brightness = pow(max(light_shown.r, max(light_shown.g, light_shown.b)), 1.0 / 2.4);
    if (others.a * brightness < least_clouds) {
        return vec3(1.0);
    }
    // With all gas spread evenly, and as it is.
    vec3 even = vec3(1e-9);
    vec3 light = vec3(1e-9);
    vec3 even_left = vec3(1.0);
    vec3 left = vec3(1.0);
    for (int i = 0; i < part_count; ++i) {
        vec4 all = part_of(sight, i);
        float more = gathered(sight, i, all, even_left.r * brightness);
        vec3 old = all.x * frame.galaxies[host].light[0] / part_unit;
        vec3 young = all.y * frame.galaxies[host].light[1] / part_unit;
        vec3 hydrogen = all.z * frame.galaxies[host].light[2] / part_unit;
        vec3 taken = all.w * dimming;
        even += (old + young + hydrogen) * even_left * mean_left(taken);
        light += (old + mix(1.0, more, clumped) * young + shining(more) * hydrogen) * left * mean_left(more * taken);
        even_left *= exp(-taken);
        left *= exp(-more * taken);
    }
    return (light + left * others.rgb) / (even + even_left * others.rgb);
}
#endif
