// What a view ray hit first: the face of a voxel.
#ifndef HIT_GLSL
#define HIT_GLSL
#include "image.glsl"
#include "rays.glsl"
#include "world.glsl"

struct Hit {
    bool is_found;
    bool is_buried;          // Nothing was found because the ray ends in solid ground.
    int level;
    ivec3 cell;
    int axis;                // Of the face.
    bool is_upper;           // The face looks along the axis, not against it.
    float t;                 // Metres along the ray.
    uint plane;              // Word offset of the leaf's plane in the sector, or zero.
    // These follow from the others and the ray.
    vec3 position;           // Inside the cell, 0 to 1.
    Ground ground;           // Around it.
    vec3 velocity;           // Of the ray there, in full-size voxels per metre.
};

Hit no_hit(bool is_buried)
{
    Ground nowhere = Ground(vec3(0.0), Slope(vec2(0.0), vec2(0.0)), 0.0);
    return Hit(false, is_buried, 0, ivec3(0), 0, false, endless, 0u, vec3(0.0), nowhere, vec3(0.0));
}
Hit make_hit(int index, ivec3 cell, int axis, bool is_upper, float t, uint plane,
    vec3 direction)
{
    Level level = frame.levels[index];
    Hit hit;
    hit.is_found = true;
    hit.is_buried = false;
    hit.level = index;
    hit.cell = cell;
    hit.axis = axis;
    hit.is_upper = is_upper;
    hit.t = t;
    hit.plane = plane;
    hit.ground = ground_at(direction, t);
    hit.velocity = on_map(hit.ground, direction);
    hit.position = clamp(ray_path(direction, t) / level.voxel + level.camera_fraction
        + vec3(level.camera_cell - cell), 0.0, 1.0);
    hit.position[axis] = is_upper ? 1.0 : 0.0;
    return hit;
}

// The plane that the voxel approximates, if any.
Plane hit_plane(Hit hit)
{
    if (hit.plane == 0u) {
        return Plane(vec3(0.0), 0.0, 0.0);
    }
    uint origin_slot = frame.levels[hit.level].origin_slot;
    return read_plane(Words(read_sector(hit.level, origin_slot, hit.cell).tree), hit.plane);
}

// What the ray through each pixel's centre hit, in 16 bytes: all zero for the sky, and only the
// lowest bit of the second word for a ray that ends in solid ground.
layout(set = 0, binding = 1, rgba32ui) uniform uimage2D hits;

// Whether any pixel of a tile shows no voxel: one or zero.
layout(set = 0, binding = 12, r32ui) uniform uimage2D open_tiles;
// Whether any tile between two pixels does. O(tiles).
bool shows_sky(ivec2 first, ivec2 last)
{
    for (int y = first.y / tile; y <= last.y / tile; ++y) {
        for (int x = first.x / tile; x <= last.x / tile; ++x) {
            if (imageLoad(open_tiles, ivec2(x, y)).x != 0u) {
                return true;
            }
        }
    }
    return false;
}

uvec4 packed_hit(Hit hit)
{
    if (!hit.is_found) {
        return uvec4(0u, hit.is_buried ? 1u : 0u, 0u, 0u);
    }
    uvec3 cell = uvec3(hit.cell);
    return uvec4(cell.x | cell.y << 14,
        cell.z | uint(hit.axis) << 14 | uint(hit.level) << 16 | uint(hit.is_upper) << 21 | 1u << 31,
        floatBitsToUint(hit.t), hit.plane);
}
bool is_hit(uvec4 stored)
{
    return stored.y >> 31 != 0u;
}
int hit_level(uvec4 stored)
{
    return int(stored.y >> 16 & 31u);
}
ivec3 hit_cell(uvec4 stored)
{
    return ivec3(stored.x & 0x3fffu, stored.x >> 14, stored.y & 0x3fffu);
}
int hit_axis(uvec4 stored)
{
    return int(stored.y >> 14 & 3u);
}
bool is_hit_upper(uvec4 stored)
{
    return (stored.y >> 21 & 1u) != 0u;
}
float hit_distance(uvec4 stored)
{
    return is_hit(stored) ? uintBitsToFloat(stored.z) : endless;
}
Hit unpacked_hit(uvec4 stored, vec3 direction)
{
    if (!is_hit(stored)) {
        return no_hit(stored.y != 0u);
    }
    return make_hit(hit_level(stored), hit_cell(stored), hit_axis(stored), is_hit_upper(stored),
        hit_distance(stored), stored.w, direction);
}
#endif
