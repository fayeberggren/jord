// The light of galaxies that are more than dots, and which of their voxels are in front of the image.
#ifndef GLOW_GLSL
#define GLOW_GLSL
#include "gas.glsl"
#include "image.glsl"

// Less light than that is black.
const float darkest = 0.05;
// How much more or less red, green, and blue light than of all of it dust takes away.
const vec3 dimming = vec3(0.75, 1.0, 4.0 / 3.0);
// How much of each that leaves. These numbers are to each other as 9, 12, and 16, so one root has all three as powers.
// O(1).
vec3 left_behind(float dust)
{
    float root = exp(-dust / 12.0);
    float fourth = root * root * (root * root);
    float eighth = fourth * fourth;
    return eighth * vec3(root, fourth, eighth);
}

// What the voxels of a galaxy shine like: a colour for each kind of light.
mat3 colours_of(uint galaxy)
{
    return frame.galaxies[galaxy].share * mat3(frame.galaxies[galaxy].light[0],
        frame.galaxies[galaxy].light[1], frame.galaxies[galaxy].light[2]);
}
// How many times as much light of old and of young stars so many parsecs away is that of stars bright enough to be drawn,
// as that of all others. It falls with that power of how far away they are. O(1).
const float undrawn_falloff = 1.4;
vec2 drawn_share(uint galaxy, float away)
{
    return pow(frame.galaxies[galaxy].resolved / max(away, 1e-3), vec2(undrawn_falloff));
}
// Pixels along each edge of the areas whose tiles are listed together.
const int area = 32;
// The width and height of a cell of the image, in pixels.
ivec2 cell_size()
{
    return area * ((ivec2(frame.image) + 8 * area - 1) / (8 * area));
}
// The list of a tile. O(1).
uint list_of(ivec2 pixel)
{
    ivec2 at = pixel / tile;
    return uint(at.y * ((int(frame.image.x) + tile - 1) / tile) + at.x);
}
// How much the dust between the camera and some distance takes away, for the ray through the middle of each tile: up
// to 16 parsecs for the first slice, and up to `slice_growth` times as far for each further one. The last one has all
// of it. That is enough to decide which bricks are needed.
layout(set = 0, binding = 14, r16f) uniform writeonly image3D written_dust;
layout(set = 0, binding = 15) uniform sampler3D dust_image;
const int slices = 16;
const float first_slice = 16.0;
const float slice_growth = 0.75;     // As a binary logarithm.
// O(1).
float slice_end(int slice)
{
    return slice == slices - 1 ? 1e30 : first_slice * exp2(slice_growth * float(slice));
}
// How much it is up to some distance from a place in the image. O(1).
float dust_before(vec2 place, float away)
{
    float slice = log2(max(away, 1e-6) / first_slice) / slice_growth;
    float last = float(slices - 2);
    float share = 1.0;
    if (slice < 0.0) {
        share = away / first_slice;
        slice = 0.0;
    } else if (slice > last) {
        slice = last + 1.0 - slice_end(slices - 2) / away;
    }
    vec3 at = vec3(place / (float(tile) * vec2(textureSize(dust_image, 0))), (slice + 0.5) / float(slices));
    return share * textureLod(dust_image, at, 0.0).r;
}
// The same, but only from slices that end closer than that, so that it does not depend on anything further away. The
// last one has no end. O(1).
float dust_well_before(vec2 place, float away)
{
    return dust_before(place, min(away * exp2(-slice_growth), slice_end(slices - 2)));
}
// How light is shown that can be of any brightness: its strongest colour never quite reaches the
// brightest one of the screen, and the others stay as much darker than that as they are.
vec3 shown_glow(vec3 light)
{
    float most = max(light.r, max(light.g, light.b));
    if (most <= 0.0) {
        return vec3(0.0);
    }
    float seen = most * most / (most + darkest);
    return light / most * (seen / (1.0 + seen));
}

// In which part of the image a box is, as its first and its last place in pixels, or false if in none. It goes from `low` to
// `high` from the camera along the edges of bricks of a grid. Only rays that are closest to that count. O(1).
bool find_in_image(vec3 low, vec3 high, uint grid, out vec2 first, out vec2 last)
{
    mat3 ways = mat3(across(frame.star_axes[0], grid), across(frame.star_axes[1], grid), across(frame.star_axes[2], grid));
    first = vec2(1e9);
    last = vec2(-1e9);
    // What is ahead of the camera along the grid, and what is behind it.
    for (int i = 0; i < 2; ++i) {
        vec2 deep = i == 0 ? vec2(low.z, high.z) : -vec2(high.z, low.z);
        if (deep.y <= 0.0) {
            continue;
        }
        deep.x = max(deep.x, 1e-6 * deep.y);
        vec2 least = max(min(low.xy / deep.x, low.xy / deep.y), -steepest());
        vec2 most = min(max(high.xy / deep.x, high.xy / deep.y), steepest());
        if (any(greaterThan(least, most))) {
            continue;
        }
        int before = 0;
        for (int corner = 0; corner < 4; ++corner) {
            vec3 way = vec3((corner & 1) == 0 ? least.x : most.x, (corner & 2) == 0 ? least.y : most.y, i == 0 ? 1.0 : -1.0) * ways;
            if (way.z > 1e-3) {
                ++before;
                vec2 place = 0.5 * frame.image + way.xy / way.z;
                first = min(first, place);
                last = max(last, place);
            }
        }
        if (before != 0 && before != 4) {
            first = vec2(-1e9);
            last = vec2(1e9);
        }
    }
    return all(lessThan(first, frame.image + 1.0)) && all(greaterThan(last, vec2(-1.0)));
}
// The direction of a view ray along the axes that count for stars, of length one. O(1).
vec3 star_ray(vec2 place)
{
    vec2 aside = (place - 0.5 * frame.image) * frame.pixel * frame.pixel;
    return normalize(frame.star_axes[2] + aside.x * frame.star_axes[0]
        + aside.y * frame.star_axes[1]);
}
// The one through the middle of a square of so many pixels. O(1).
vec3 middle_ray(ivec2 corner, int pixels)
{
    return star_ray(vec2(corner) + 0.5 * float(pixels));
}
#endif
