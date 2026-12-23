// Where galaxies have stars and dust, as in src/anatomy.rs and src/galaxy.rs. All lengths are in
// parsecs, along a galaxy's axes from its middle.
#ifndef GALAXY_GLSL
#define GALAXY_GLSL
#include "world.glsl"

// Shares of the old stars, and by how much further from the middle of the disc there are e times
// fewer: of old stars, twice, of young ones, and of shining hydrogen. The stars that make hydrogen
// shine are within 19 parsecs, by Reid and others, "Trigonometric Parallaxes of High-mass Star-forming
// Regions: Our View of the Milky Way", 2019, and the hydrogen reaches further.
const vec2 old_shares = vec2(0.96, 0.04);
const vec3 thin_heights = vec3(300.0, 90.0, 30.0);
const float thick_height = 900.0;
// The same of dust, where there is none and where there is much. That is in clouds, which are no taller
// than wide. Between that, it is halfway where there is `dense_dust` times as much as around the sun.
const vec2 dust_heights = vec2(150.0, 35.0);
const float dense_dust = 1.0;
// How much light the dust around the sun takes away for each parsec. That is for 12 solar masses of gas
// above a square parsec, of which 20 take away one magnitude: Bohlin, Savage, and Drake, "A survey of
// interstellar H I from L alpha absorption measurements. II.", 1978.
const float dust = 0.0020;
// How much more or less red, green, and blue light than of all of it dust takes away.
const vec3 dimming = vec3(0.75, 1.0, 1.33);
// The cube of swirls repeats after so many parsecs, and moves things by about so many, in a disc as
// thick as around the sun. It is turned.
const float swirls_width = 1700.0;
const float swirls_texels = 128.0;
const float swirls_reach = 45.0;
const mat3 swirls_turn = mat3(0.6, 0.48, 0.64, -0.8, 0.36, 0.48, 0.0, -0.8, 0.6);

// The maps of discs: how many old stars, young ones, how much dust, and how much shining hydrogen are
// above and below each place, relative to around the sun.
layout(set = 0, binding = 9) uniform sampler2DArray small_maps;
layout(set = 0, binding = 10) uniform sampler2DArray large_maps;
layout(set = 0, binding = 11) uniform sampler3D swirls;

// What is above and below a place in a disc: the mean of a patch that is as long as `along` and as
// wide as `across`. O(1).
vec4 columns_at(uint galaxy, vec2 place, vec2 along, vec2 across)
{
    float reach = frame.galaxies[galaxy].reach;
    float scale = inversesqrt(1.0 + dot(place, place) / (reach * reach));
    vec2 on_map = place * scale / reach;
    vec2 small_map = frame.galaxies[galaxy].small_map;
    vec2 large_map = frame.galaxies[galaxy].large_map;
    vec4 columns = vec4(0.0);
    if (max(small_map.y, large_map.y) < 1.0) {
        float ring = length(on_map) * float(profile_steps - 1);
        int first = min(int(ring), profile_steps - 2);
        vec2 parts[4];
        for (int i = 0; i < 4; ++i) {
            parts[i] = unpackHalf2x16(frame.galaxies[galaxy].profile[2 * first + i]);
        }
        columns = mix(vec4(parts[0], parts[1]), vec4(parts[2], parts[3]), ring - float(first));
    }
    // Further out, the map is narrower along the way from the middle.
    vec2 changes[2] = vec2[](along, across);
    for (int i = 0; i < 2; ++i) {
        changes[i] = 0.5 * scale / reach * (changes[i] - on_map * dot(on_map, changes[i]));
    }
    vec2 texel = 0.5 + 0.5 * on_map;
    if (small_map.y > 0.0 && large_map.y < 1.0) {
        columns = mix(columns, textureGrad(small_maps, vec3(texel, small_map.x),
            changes[0], changes[1]), small_map.y);
    }
    if (large_map.y > 0.0) {
        columns = mix(columns, textureGrad(large_maps, vec3(texel, large_map.x),
            changes[0], changes[1]), large_map.y);
    }
    return columns;
}
// How far the middle of a disc is above its plane at some place, and how thick it is there, relative
// to around the sun. O(1).
vec2 middle_at(uint galaxy, vec2 place)
{
    float radius = length(place);
    float lengths = radius / frame.galaxies[galaxy].disc_length;
    float thickness = frame.galaxies[galaxy].thickness * exp(max((lengths - 3.5) / 3.8, 0.0));
    vec4 warp = frame.galaxies[galaxy].warp;
    float share = clamp((radius - warp.y) / warp.z, 0.0, 1.0);
    if (warp.x == 0.0 || share == 0.0) {
        return vec2(0.0, thickness);
    }
    return vec2(warp.x * pow(share, 1.33) * sin(atan(-place.y, place.x) - warp.w), thickness);
}
// Where on the map of a disc everything is that is at a place, and how much denser than the mean dust is
// there, as in src/swirls.rs. Nothing smaller than `size` can be seen. O(1).
vec4 moved(uint galaxy, vec3 place, float size)
{
    float thickness = frame.galaxies[galaxy].thickness;
    float level = log2(max(size * swirls_texels / (swirls_width * thickness), 1.0));
    if (level > 5.0) {
        return vec4(place, 1.0);
    }
    vec4 swirl = textureLod(swirls, swirls_turn * place / (swirls_width * thickness), level);
    return vec4(place + swirls_reach * thickness * swirl.xyz, swirl.w);
}
// Old stars that are not in the disc, relative to around the sun, where nothing smaller than `size`
// can be seen. O(1).
float round_stars(uint galaxy, vec3 place, float size)
{
    vec3 bulge_size = frame.galaxies[galaxy].bulge_size;
    float distance = length(place);
    // What is brightest in the middle is as bright as the mean there.
    place *= max(0.35 * size / max(distance, 1e-3), 1.0);
    vec2 turn = frame.galaxies[galaxy].bar_turn;
    vec3 beside = abs(vec3(place.x * turn.x - place.y * turn.y, place.x * turn.y + place.y * turn.x,
        place.z));
    float stars = 0.0;
    float bulge = frame.galaxies[galaxy].bulge_density;
    if (bulge > 0.0) {
        float relative = max(length(beside / bulge_size), 1e-3);
        stars += bulge * exp(-frame.galaxies[galaxy].bulge_cusp * log(relative)
            - frame.galaxies[galaxy].bulge_bend * pow(relative, frame.galaxies[galaxy].bulge_power));
    }
    float bar = frame.galaxies[galaxy].bar_density;
    vec2 end = frame.galaxies[galaxy].bar_end;
    if (bar > 0.0 && beside.x < end.y) {
        vec3 bar_size = frame.galaxies[galaxy].bar_size;
        float across = beside.y / bar_size.y;
        stars += bar * (1.0 - smoothstep(end.x, end.y, beside.x))
            * exp(-beside.x / bar_size.x - across * across - beside.z / bar_size.z);
    }
    float halo_size = frame.galaxies[galaxy].halo_size;
    vec3 around = vec3(length(place.xy), place.z / 0.6, halo_size) / halo_size;
    return stars + frame.galaxies[galaxy].halo_density * pow(dot(around, around), -1.4);
}
// The mean of three thin layers between two distances from the middle of the disc, relative to that
// middle. O(1).
vec3 layers_between(vec3 heights, float from, float to)
{
    // Closer to each other, numbers are not exact enough for that.
    if (abs(to - from) < 1.0) {
        return exp(-abs(0.5 * (from + to)) / heights);
    }
    vec3 below = sign(from) * heights * (1.0 - exp(-abs(from) / heights));
    vec3 above = sign(to) * heights * (1.0 - exp(-abs(to) / heights));
    return (above - below) / (to - from);
}
// How much light dust takes away for each parsec between the same distances, of which there is so much
// above and below. O(1).
float dust_between(float column, float from, float to)
{
    float denser = column / dense_dust;
    float height = mix(dust_heights.y, dust_heights.x, 1.0 / (1.0 + denser * denser));
    return dust * column * dust_heights.x / height * layers_between(vec3(height), from, to).x;
}
// How long steps through a galaxy with a disc can be: across the disc, by how thick it is and how far
// away, along it, by how far from the axis and the disc that is, around the middle, and close to the camera.
const vec2 steps_across = vec2(90.0, 0.5);
const vec3 steps_along = vec3(0.05, 0.15, 0.3);
const vec2 steps_around = vec2(0.1, 0.25);
const vec2 steps_ahead = vec2(12.0, 0.2);
// O(1).
float disc_step(uint galaxy, vec3 place, vec2 middle, vec3 direction, float distance)
{
    float disc_length = frame.galaxies[galaxy].disc_length;
    vec4 steps = vec4(
        dot(steps_across, vec2(middle.y, abs(place.z - middle.x))) / max(abs(direction.z), 1e-6),
        dot(steps_along, vec3(disc_length, length(place.xy), abs(place.z)))
            / max(length(direction.xy), 1e-6),
        dot(steps_around, vec2(disc_length, length(place))),
        dot(steps_ahead, vec2(middle.y, distance)));
    return min(min(steps.x, steps.y), min(steps.z, steps.w));
}
// Where a ray that begins at the camera is inside of a galaxy: its place closest to the middle, how
// far from the camera that is, and how far before and after it the ray leaves. O(1).
bool passes(uint galaxy, vec3 direction, out vec3 closest, out float distance, out float half_way)
{
    vec3 camera = frame.galaxies[galaxy].camera;
    float bounds = frame.galaxies[galaxy].bounds;
    distance = -dot(camera, direction);
    closest = camera + distance * direction;
    float square = bounds * bounds - dot(closest, closest);
    half_way = sqrt(max(square, 0.0));
    return square > 0.0 && distance > -half_way;
}
#endif
