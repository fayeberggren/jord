// Pieces of ground as rays see them, whether one at a time or all through a part of the image.
#ifndef PIECES_GLSL
#define PIECES_GLSL
#include "image.glsl"
#include "rays.glsl"
#include "world.glsl"

// Pixels along each edge of the areas that share a list of pieces.
const int ground_area = 32;

// How much larger than it is a piece counts, in cells, so that nothing shows between two that do
// not quite agree where they meet. Pieces with a bend may reach that much further out of their
// straight boxes.
const float seam = 0.02;
const float coarse_seam = 0.15;
const float greatest_bend = 0.26;
float margin_of(uint kind)
{
    return (kind_level(kind) == 0 ? seam : coarse_seam)
        + ((kind & is_bent) != 0u ? greatest_bend : 0.0);
}

// What the ray through a place in the image crosses in a piece for each metre of depth, in cells.
// Places count from the middle of the image, in pixels.
vec3 way_in(Placed piece, vec2 place)
{
    return piece.ahead + place.x * piece.right + place.y * piece.down;
}

// A part of the image, from its upper left to its lower right corner, as such places.
struct Part {
    vec2 first;
    vec2 last;
};
Part part_at(ivec2 pixel, int edge)
{
    vec2 first = vec2(pixel) - 0.5 * frame.image;
    return Part(first, first + float(edge));
}

// Between which depths rays through a part of the image may meet something in a piece: none if the
// first is larger. O(1).
vec2 crossing_of(Placed piece, Part part, bool starts_inside)
{
    // Of all ways through the part, the least and the most along each axis.
    vec3 right[2] = vec3[](part.first.x * piece.right, part.last.x * piece.right);
    vec3 down[2] = vec3[](part.first.y * piece.down, part.last.y * piece.down);
    vec3 least = piece.ahead + min(right[0], right[1]) + min(down[0], down[1]);
    vec3 most = piece.ahead + max(right[0], right[1]) + max(down[0], down[1]);
    float margin = margin_of(piece.kind);
    vec3 low = vec3(unpacked_cell(piece.least)) - margin - piece.eye;
    vec3 high = vec3(unpacked_cell(piece.most)) + margin - piece.eye;
    // Rays reach a side in front of the camera no sooner than the fastest one, and leave the other
    // no later than the slowest one if all go that way.
    vec3 enter = mix(mix(vec3(0.0), mix(vec3(endless), high / least, lessThan(least, vec3(0.0))),
        lessThan(high, vec3(0.0))), mix(vec3(endless), low / most, greaterThan(most, vec3(0.0))),
        greaterThan(low, vec3(0.0)));
    vec3 leave = mix(mix(vec3(endless), low / most, lessThan(most, vec3(0.0))), high / least,
        greaterThan(least, vec3(0.0)));
    vec2 crossing = vec2(max(enter.x, max(enter.y, enter.z)), min(leave.x, min(leave.y, leave.z)));
    if (starts_inside) {
        // They may be inside until they get to the air above the surface.
        return crossing;
    }
    // All is air above the upper plane of the slab, and rays get down to that no sooner than the
    // steepest one.
    float height = dot(piece.normal, piece.eye - float(chunk_edge / 2)) - piece.air - 2.0 * margin;
    vec2 slopes = vec2(dot(piece.normal, piece.right), dot(piece.normal, piece.down));
    float fall = dot(piece.normal, piece.ahead) + min(part.first.x * slopes.x, part.last.x * slopes.x)
        + min(part.first.y * slopes.y, part.last.y * slopes.y);
    if (height + crossing.x * fall > 0.0) {
        crossing.x = fall < 0.0 ? -height / fall : endless;
    }
    return crossing;
}
#endif
