// How rays go through bricks of gas.
//
// Every pixel has a ray of its own. Rays of an area of the image go through the bricks of the grid that they are closest to,
// slab by slab. What a slab holds changes evenly from each voxel to the next, and a ray meets that where the slab has its
// middle, times the way that it goes through the slab within the brick. As voxels point at the camera, it does not leave them
// on that way.
#ifndef BRICKS_GLSL
#define BRICKS_GLSL
#include "glow.glsl"

// A grid as rays go along it or, plus `against`, against it: that is the side of a ray.
const uint against = 64u;
uint grid_of(uint side)
{
    return side & against - 1u;
}
// The side of a ray by the grid that is closest to it. O(1).
uint side_of(vec3 ray)
{
    vec3 size = abs(ray);
    uint axis = size.x >= max(size.y, size.z) ? 0u : size.y >= size.z ? 1u : 2u;
    vec3 along = turned(ray, axis * leans * leans);
    uvec2 lean = min(uvec2((along.xy / along.z + 1.0) * (0.5 * float(leans))), leans - 1u);
    return (axis * leans + lean.y) * leans + lean.x + (along.z < 0.0 ? against : 0u);
}
// That of the ray through the middle of the area that a pixel is in, which counts for all of the area. O(1).
uint side_at(ivec2 pixel)
{
    return side_of(middle_ray(pixel / area * area, area));
}
// A direction along the edges of bricks as rays of a side have them, for which the one along the grid leads ahead. O(1).
vec3 ahead(vec3 way, uint side)
{
    vec3 along = leaning(way, grid_of(side));
    return vec3(along.xy, side >= against ? -along.z : along.z);
}
// The three axes of the image, so that a way as `ahead` has it times these leads to its place there. O(1).
mat3 image_axes(uint side)
{
    float forward = side >= against ? -1.0 : 1.0;
    mat3 ways;
    for (int i = 0; i < 3; ++i) {
        ways[i] = across(frame.star_axes[i], grid_of(side)) * vec3(1.0, 1.0, forward);
    }
    return ways;
}
// How long a step along the axis of the grid is for a ray of length one.
float step_length(vec3 along)
{
    return 1.0 / along.z;
}
// Some slabs of a brick, and which pixels of the area may be behind them. An area has a list of them, in groups one behind the
// other.
struct Piece {
    // Its number, the first and the last slab that rays meet from bits 16 and 19 on, and from bit 24 on two bits for each edge
    // across the brick: whether it leaves out the first half along that, and whether it has the second one.
    uint brick;
    uint pixels;             // The first and the last ones along both edges of the area: 5 bits each.
    uint within;             // How much of the light in the group is in front of it, and the square of that: 16 bits each.
};
const uint piece_words = 3u;
uint index_of(Piece piece)
{
    return piece.brick & 0xffffu;
}
ivec2 slabs_of(Piece piece)
{
    return ivec2(piece.brick >> 16 & 7u, piece.brick >> 19 & 7u);
}
uint halves_of(Piece piece)
{
    return piece.brick >> 24;
}
const uint both_halves = 10u;
// Whether it may be in front of any pixels from the first one to the last one. O(1).
bool is_in_front(Piece piece, ivec2 first, ivec2 last)
{
    ivec4 pixels = ivec4(piece.pixels & 31u, piece.pixels >> 5 & 31u, piece.pixels >> 10 & 31u, piece.pixels >> 15);
    return all(lessThanEqual(pixels.xy, last)) && all(greaterThanEqual(pixels.zw, first));
}
struct Group {
    float end;               // How deep it goes along the axis, in parsecs.
    uint pieces;             // The first piece after it.
};
const uint group_words = 2u;
// Each list has its groups first, and then all pieces.
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Groups { Group at[]; };
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Pieces { Piece at[]; };
Groups groups_at(TileGas list)
{
    return Groups(uint64_t(frame.listed) + 4ul * uint64_t(list.first));
}
Pieces pieces_at(TileGas list)
{
    return Pieces(uint64_t(frame.listed) + 4ul * uint64_t(list.first + group_words * list.count));
}

// The boundaries of a part of a brick as rays of a side have them, in widths of its voxels from the camera.
struct Bounds {
    float front;             // How deep the first slab of the brick begins.
    vec4 part;               // The faces of the part across the brick.
};
// O(1).
Bounds bounds_of(vec3 corner, uint side, uint halves)
{
    return Bounds(side >= against ? -corner.z - float(slabs * longer) : corner.z,
        corner.xyxy + 4.0 * vec4(halves & 1u, halves >> 2 & 1u, 1u + (halves >> 1 & 1u), 1u + (halves >> 3)));
}
// One for each step aside, for rays that go nowhere aside as well.
vec2 inverse_of(vec2 aside)
{
    return 1.0 / mix(aside, vec2(1e-20), equal(aside, vec2(0.0)));
}
// From where to where a ray goes through some slabs of a part of a brick, counted in slabs from its front. O(1).
vec2 slabs_met(Bounds bounds, vec2 inverse, ivec2 range)
{
    vec4 ends = (bounds.part * inverse.xyxy - bounds.front) / float(longer);
    vec2 near = min(ends.xy, ends.zw);
    vec2 far = max(ends.xy, ends.zw);
    // What is behind the camera does not count.
    return vec2(max(max(near.x, near.y), max(float(range.x), -bounds.front / float(longer))),
        min(min(far.x, far.y), float(range.y + 1)));
}
// How much of a slab is between two such places.
float share_met(vec2 met, int slab)
{
    return max(min(met.y, float(slab + 1)) - max(met.x, float(slab)), 0.0);
}
// How deep a slab has its middle.
float middle_of(Bounds bounds, int slab)
{
    return bounds.front + float(longer) * (float(slab) + 0.5);
}
// What a ray meets in a slab. Beside the brick, its last voxel there counts. O(1).
vec4 met_in(vec3 in_layers, vec3 corner, uint side, vec2 aside, int slab, float middle)
{
    vec2 place = clamp(fma(aside, vec2(middle), -corner.xy), 0.0, 8.0);
    return samples_at(in_layers, place, side >= against ? slabs - 1 - slab : slab);
}
// How much the dust between the camera and some distance takes away, for the ray through a place in the image.
// O(pieces in front of the area).
float dust_up_to(vec2 place, float away)
{
    ivec2 pixel = ivec2(place);
    TileGas list = frame.tiles_gas.lists[list_of(pixel)];
    uint side = side_at(pixel);
    vec3 straight = ahead(star_ray(place), side);
    vec2 aside = straight.xy / straight.z;
    vec2 inverse = inverse_of(aside);
    float along = step_length(straight);
    float end = away / along;
    ivec2 in_area = pixel % area;
    Groups groups = groups_at(list);
    Pieces pieces = pieces_at(list);
    float taken = 0.0;
    uint next = 0u;
    float begin = 0.0;
    for (uint group = 0u; group < list.count && begin < end; ++group) {
        uint after = groups.at[group].pieces;
        for (; next < after; ++next) {
            Piece piece = pieces.at[next];
            // The place can be up to one pixel beside those of the piece.
            if (!is_in_front(piece, in_area - 1, in_area + 1)) {
                continue;
            }
            uint index = index_of(piece);
            vec3 corner = gas.drawn[index].corner;
            Bounds bounds = bounds_of(corner, side, halves_of(piece));
            ivec2 range = slabs_of(piece);
            vec2 inside = slabs_met(bounds, inverse, range);
            inside.y = min(inside.y, (8.0 * end / gas.drawn[index].width - bounds.front) / float(longer));
            float sum = 0.0;
            for (int slab = range.x; slab <= range.y; ++slab) {
                float share = share_met(inside, slab);
                if (share > 0.0) {
                    sum += share * met_in(gas.drawn[index].in_layers, corner, side, aside, slab, middle_of(bounds, slab)).w;
                }
            }
            taken += sum * along * gas.drawn[index].dust;
        }
        begin = groups.at[group].end;
    }
    return taken;
}
#endif
