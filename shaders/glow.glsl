// The light of galaxies that are more than dots, added up from the voxels along a view ray, and what the
// dust in these leaves of it.
//
// Large voxels are gone through once for squares of 4x4 pixels, as they look almost the same from all of
// them, and small ones for each pixel. How much light and dust of the large ones is closer than some
// distance is kept, so that each of the small ones is put where it is between them.
#ifndef GLOW_GLSL
#define GLOW_GLSL
#include "gas.glsl"
#include "image.glsl"

// Behind dust that leaves less than e^-most_taken, nothing can be seen.
const float most_taken = 7.0;
// Less light than that is black.
const float darkest = 0.05;
// How much more or less red, green, and blue light than of all of it dust takes away.
const vec3 dimming = vec3(0.75, 1.0, 1.33);
// Voxels that look less than so many pixels wide are small.
const float small = 4.0;
// Pixels along each edge of the squares.
const int square = 4;

// What is sent along a ray up to some place, and how much light the dust there takes away from what is
// behind it.
struct Passed {
    vec3 light;
    float taken;
};
// What the voxels of a galaxy shine like: a colour for each kind of light.
mat3 colours_of(uint galaxy)
{
    return frame.galaxies[galaxy].share * mat3(frame.galaxies[galaxy].light[0],
        frame.galaxies[galaxy].light[1], frame.galaxies[galaxy].light[2]);
}
// How much of the light of old and of young stars so many parsecs away is not that of stars bright enough to be
// drawn, and all of the other light. O(1).
vec3 undrawn(uint galaxy, float away)
{
    return vec3(1.0 / (1.0 + pow(frame.galaxies[galaxy].resolved / max(away, 1e-3), vec2(1.4))), 1.0);
}
// Adds a part of a ray to all of it that is closer to the camera, with what each parsec of it has. `left` is how
// much light gets from there to the camera. O(1).
void pass_through(vec3 light, float dust, float way, inout vec3 left, inout Passed all)
{
    float taken = dust * way;
    vec3 dimmed = taken * dimming;
    // The mean of what the dust in this part lets through is (1 - exp(-dimmed)) / dimmed, and nearly this.
    all.light += light * way * left / (1.0 + dimmed * (0.5 + dimmed / 12.0));
    all.taken += taken;
    left *= exp(-dimmed);
}

// A brick or an eighth of one, together with how much it shows instead of the brick around it.
struct Piece {
    vec4 cube;               // The way to its middle from the camera, and half of its width, in widths of the brick.
    float width;             // Of the brick, in parsecs.
    vec4 most;
    vec4 most_around;        // The same of the brick around it.
    // Where the camera would be in the image of samples, for this brick and for the one around it.
    vec3 origin;
    vec3 origin_around;
    float share;
    uint galaxy;
};
// Pixels along each edge of the areas that share a list of large voxels.
const int area = 32;
// The lists of a tile and of an area. O(1).
uint list_of(ivec2 pixel)
{
    ivec2 at = pixel / tile;
    return uint(at.y * ((int(frame.image.x) + tile - 1) / tile) + at.x);
}
uint area_list_of(ivec2 pixel)
{
    ivec2 tiles = (ivec2(frame.image) + tile - 1) / tile;
    ivec2 at = pixel / area;
    return uint(tiles.x * tiles.y + at.y * ((int(frame.image.x) + area - 1) / area) + at.x);
}
// The way to the middle of a piece from the camera, and half of its width, in widths of its brick. O(1).
vec4 cube_of(uint packed)
{
    vec4 cube = (packed & is_whole) != 0u ? vec4(0.5) : vec4(0.5 * vec3(eighth(number_of(packed))) + 0.25, 0.25);
    return cube - vec4(gas.drawn[brick_of(packed)].camera, 0.0);
}
Piece unpacked_piece(uint packed)
{
    uint index = brick_of(packed);
    Drawn drawn = gas.drawn[index];
    Piece piece;
    piece.cube = cube_of(packed);
    piece.width = drawn.width;
    piece.share = share_of(drawn.within);
    piece.most = drawn.most;
    piece.most_around = drawn.most_around;
    piece.origin = place_in_samples(index, drawn.camera);
    piece.origin_around = place_in_samples(brick_of(drawn.within),
        0.5 * (drawn.camera + vec3(eighth(number_of(drawn.within)))));
    piece.galaxy = drawn.galaxy;
    return piece;
}
// What there is at two places in it, in widths of the brick from the camera, at once, so that none of the samples
// waits for the other. O(1).
vec4[2] held_at(Piece piece, vec3 first, vec3 second)
{
    first *= across_samples;
    second *= across_samples;
    vec4 held[2] = vec4[](samples_at(piece.origin + first), samples_at(piece.origin + second));
    held[0] *= piece.most;
    held[1] *= piece.most;
    if (piece.share < 1.0) {
        vec4 around[2] = vec4[](samples_at(piece.origin_around + 0.5 * first),
            samples_at(piece.origin_around + 0.5 * second));
        held[0] = mix(piece.most_around * around[0], held[0], piece.share);
        held[1] = mix(piece.most_around * around[1], held[1], piece.share);
    }
    return held;
}
vec3 inverse_of(vec3 ray)
{
    return 1.0 / mix(ray, vec3(1e-9), lessThan(abs(ray), vec3(1e-9)));
}
// From where to where a ray is in a cube around a place, both relative to the camera, with half of its width in
// the last part. Two cubes beside each other have exactly the same plane between them, so no ray gets through
// there. O(1).
vec2 ends_in(vec3 inverse, vec4 cube)
{
    vec3 first = (cube.xyz - cube.w) * inverse;
    vec3 second = (cube.xyz + cube.w) * inverse;
    vec3 enter = min(first, second);
    vec3 leave = max(first, second);
    return vec2(max(max(enter.x, enter.y), max(enter.z, 0.0)), min(leave.x, min(leave.y, leave.z)));
}

// How long the way between two ends is, relative to how far away it is. So a cube counts as much as it looks
// large. O(1).
float way_in(vec2 ends, float width)
{
    const float closest = 1e-6;
    return log(max(ends.y * width, closest) / max(ends.x * width, closest));
}

// What large voxels send and take up to different distances: up to 16 parsecs in the first slice, and up to
// `slice_growth` times as far in each further one. The last one has all of it.
// The second image has how much the dust in small ones takes away.
layout(set = 0, binding = 13, rgba16f) uniform writeonly image3D written_ways;
layout(set = 0, binding = 16, r16f) uniform writeonly image3D written_dust;
layout(set = 0, binding = 14) uniform sampler3D ways[2];
// How much of the way of the ray through the middle of each square is in small voxels, as `way_in` measures it.
layout(set = 0, binding = 17, r32f) uniform image2D small_ways;
const int slices = 16;
const float first_slice = 16.0;
const float slice_growth = 0.75;     // As a binary logarithm.
// O(1).
float slice_end(int slice)
{
    return slice == slices - 1 ? 1e30 : first_slice * exp2(slice_growth * float(slice));
}
// Where something at a distance is between slices, from 0 to 1, and which share of it counts. O(1).
vec2 between_slices(float away)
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
    return vec2((slice + 0.5) / float(slices), share);
}
// Around a pixel are the middles of four squares. Where large voxels end beside small ones, the rays of some of these
// meet large ones, and those of others do not, and only squares count that meet as much of small ones as the pixel
// does. This is the place between them that has as much of each. O(1).
vec2 place_between_squares(vec2 place, float way)
{
    // By how many pixels ways may differ in squares that see the same.
    const float same = 3.0;
    vec2 at = place / float(square) - 0.5;
    vec2 low = floor(at);
    vec2 part = at - low;
    vec2 sum = vec2(0.0);
    float all = 1e-30;
    ivec2 last = imageSize(small_ways) - 1;
    for (int i = 0; i < 4; ++i) {
        ivec2 step = ivec2(i & 1, i >> 1);
        float off = (imageLoad(small_ways, clamp(ivec2(low) + step, ivec2(0), last)).x - way) / (same * frame.pixel);
        vec2 close = mix(1.0 - part, part, vec2(step));
        float share = close.x * close.y / (1.0 + off * off * off * off);
        sum += share * vec2(step);
        all += share;
    }
    return (low + sum / all + 0.5) * float(square);
}
// The light of large voxels at a place in the image that are closer than some parsecs, and how much their
// dust takes away. O(1).
Passed large_ones(vec2 place, float away)
{
    vec2 slice = between_slices(away);
    vec4 all = slice.y * textureLod(ways[0], vec3(place / (float(square) * vec2(textureSize(ways[0], 0))), slice.x), 0.0);
    return Passed(all.rgb, all.a);
}
// How much the dust in all voxels closer than that takes away. O(1).
float dust_before(vec2 place, float away)
{
    vec2 slice = between_slices(away);
    vec3 at = vec3(place / (float(square) * vec2(textureSize(ways[0], 0))), slice.x);
    return slice.y * (textureLod(ways[0], at, 0.0).a + textureLod(ways[1], at, 0.0).r);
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

// The direction of a view ray along the axes that count for stars, of length one. O(1).
vec3 star_ray(vec2 place)
{
    vec2 aside = (place - 0.5 * frame.image) * frame.pixel * frame.pixel;
    return normalize(frame.star_axes[2] + aside.x * frame.star_axes[0]
        + aside.y * frame.star_axes[1]);
}
// All rays of a square of so many pixels are in a cone around the one through its middle, and at distance one, this is
// how far they are from that at most: half of the way between two corners, and some more. O(1).
vec3 middle_ray(ivec2 corner, int pixels)
{
    return star_ray(vec2(corner) + 0.5 * float(pixels));
}
float cone_width(int pixels)
{
    return 0.75 * frame.pixel * float(pixels);
}
// Whether the largest brick of a galaxy is there, and such a cone meets any of the galaxy. O(1).
bool is_near(uint galaxy, vec3 middle, float wide)
{
    vec3 way = -frame.galaxies[galaxy].camera;
    vec3 direction = vec3(dot(middle, frame.galaxies[galaxy].axes[0]),
        dot(middle, frame.galaxies[galaxy].axes[1]), dot(middle, frame.galaxies[galaxy].axes[2]));
    float bounds = frame.galaxies[galaxy].bounds;
    float along = dot(way, direction);
    if (along <= -bounds || length(way - along * direction) >= bounds + wide * max(along, 0.0)) {
        return false;
    }
    uint largest = frame.galaxies[galaxy].gas_root + 1u;
    uint life = gas.bricks[largest].life;
    return life != 0u && life == frame.gas_roots[largest - 1u].life;
}
#endif
