// How rays go through bricks of gas.
//
// Rays of an area of the image go through the voxels layer by layer along the axis that they are closest to. In the
// middle of each layer, a ray meets what the voxels around that place hold, which changes evenly between their middles.
#ifndef BRICKS_GLSL
#define BRICKS_GLSL
#include "glow.glsl"

// The axis that a ray is closest to, plus three for rays that go against it. O(1).
uint side_of(vec3 ray)
{
    vec3 size = abs(ray);
    uint axis = size.x >= max(size.y, size.z) ? 0u : size.y >= size.z ? 1u : 2u;
    return axis + (ray[axis] < 0.0 ? 3u : 0u);
}
// That of the ray through the middle of the area that a pixel is in, which counts for all of the area. O(1).
uint side_at(ivec2 pixel)
{
    return side_of(middle_ray(pixel / area * area, area));
}
// A direction along the axes as rays of a side have them: the two others, and how far it leads along that one. O(1).
vec3 turned(vec3 way, uint side)
{
    uint axis = side % 3u;
    return vec3(way[(axis + 1u) % 3u], way[(axis + 2u) % 3u], side > 2u ? -way[axis] : way[axis]);
}
// How long a step along the axis is for a ray that goes aside so far with each.
float step_length(vec2 aside)
{
    return sqrt(1.0 + dot(aside, aside));
}

// Rays through voxels that look large are further apart than pixels: 2^n of these, with n for the size.
const int sizes = 4;

// Some layers of a brick that rays of one size go through, and which rays of the area may meet them. An area has a list
// of them, in groups one behind the other.
struct Piece {
    // Its number, the first and the last layer, the size of the rays in bits 22 and 23, and then two bits for each other
    // axis: whether it leaves out the first half of the brick along that, and whether it has the second one.
    uint brick;
    uint rays;               // The first ones along both edges of the area, and how many follow: 5 bits each.
    uint within;             // How much of the light in the group is in front of it, and the square of that: 16 bits each.
};
const uint piece_words = 3u;
uint index_of(Piece piece)
{
    return piece.brick & 0xffffu;
}
ivec2 layers_of(Piece piece)
{
    return ivec2(piece.brick >> 16 & 7u, piece.brick >> 19 & 7u);
}
int size_of(Piece piece)
{
    return int(piece.brick >> 22 & 3u);
}
uint halves_of(Piece piece)
{
    return piece.brick >> 24 & 15u;
}
const uint both_halves = 10u;
// The first and the last ones along both edges. O(1).
ivec4 rays_of(Piece piece)
{
    ivec2 first = ivec2(piece.rays & 31u, piece.rays >> 5 & 31u);
    return ivec4(first, first + ivec2(piece.rays >> 10 & 31u, piece.rays >> 15 & 31u));
}
struct Group {
    float end;               // How deep it goes along the axis, in parsecs.
    uint pieces;             // The first piece after it, and from bit 28 on a bit for each size of rays in it.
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

// The boundaries of a part of a brick as rays of a side have them, in its voxels. Depths are from the camera along the axis
// of the side.
struct Bounds {
    float front;             // How deep the first layer of the brick begins.
    vec4 part;               // The faces of the part along both other axes, from the camera.
};
// O(1).
Bounds bounds_of(uint index, uint side, uint halves)
{
    uint axis = side % 3u;
    vec3 corner = vec3(gas.drawn[index].corner[axis + 1u], gas.drawn[index].corner[axis + 2u], gas.drawn[index].corner[axis + 3u]);
    return Bounds(side > 2u ? -corner.z - 8.0 : corner.z,
        corner.xyxy + 4.0 * vec4(halves & 1u, halves >> 2 & 1u, 1u + (halves >> 1 & 1u), 1u + (halves >> 3)));
}
// Between which depths a ray is in some layers of a part of a brick, in voxels from the front of the brick. O(1).
vec2 length_in(Bounds bounds, vec2 aside, ivec2 layers)
{
    vec2 inverse = 1.0 / mix(aside, vec2(1e-20), equal(aside, vec2(0.0)));
    vec2 one = bounds.part.xy * inverse;
    vec2 other = bounds.part.zw * inverse;
    vec2 near = min(one, other);
    vec2 far = max(one, other);
    // What is behind the camera does not count.
    return vec2(clamp(max(near.x, near.y) - bounds.front, max(float(layers.x), -bounds.front), 8.0),
        clamp(min(far.x, far.y) - bounds.front, 0.0, float(layers.y + 1)));
}
// How far a ray goes in the image of all bricks for each step along the axis of a side. O(1).
vec3 way_in_image(vec2 aside, uint side)
{
    uint axis = side % 3u;
    vec3 way = vec3(aside, side > 2u ? -1.0 : 1.0);
    return 0.125 * across_samples * (axis == 0u ? way.zxy : axis == 1u ? way.yzx : way);
}
// How much the dust between the camera and some distance takes away, for the ray through a place in the image.
// O(pieces in front of the area).
float dust_up_to(vec2 place, float away)
{
    ivec2 pixel = ivec2(place);
    TileGas list = frame.tiles_gas.lists[list_of(pixel)];
    uint side = side_at(pixel);
    vec3 straight = turned(star_ray(place), side);
    vec2 aside = straight.xy / straight.z;
    float longer = step_length(aside);
    float end = away / longer;
    vec2 in_area = place - 0.5 - vec2(pixel / area * area);
    Groups groups = groups_at(list);
    Pieces pieces = pieces_at(list);
    uint count = list.count == 0u ? 0u : groups.at[list.count - 1u].pieces & 0xfffffffu;
    float taken = 0.0;
    for (uint i = 0u; i < count; ++i) {
        Piece piece = pieces.at[i];
        ivec4 rays = rays_of(piece);
        // Between two rays that meet it, or beside one.
        vec2 near = in_area * exp2(-float(size_of(piece)));
        if (any(lessThan(near, vec2(rays.xy) - 1.0)) || any(greaterThan(near, vec2(rays.zw) + 1.0))) {
            continue;
        }
        uint index = index_of(piece);
        Bounds bounds = bounds_of(index, side, halves_of(piece));
        vec3 way = way_in_image(aside, side);
        vec2 inside = length_in(bounds, aside, layers_of(piece));
        inside.y = min(inside.y, 8.0 * end / gas.drawn[index].width - bounds.front);
        float sum = 0.0;
        for (float layer = floor(inside.x); layer < inside.y; layer += 1.0) {
            vec2 here = clamp(inside, layer, layer + 1.0);
            float deep = bounds.front + 0.5 * (here.x + here.y);
            sum += (here.y - here.x) * samples_at(fma(vec3(deep), way, gas.drawn[index].camera_in_image)).w;
        }
        taken += sum * longer * gas.drawn[index].dust / whole;
    }
    return taken;
}
#endif
