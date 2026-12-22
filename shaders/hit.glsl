// What a view ray hit first: the face of a voxel.
#ifndef HIT_GLSL
#define HIT_GLSL
#include "rays.glsl"
#include "world.glsl"

struct Hit {
    bool is_found;
    int level;
    ivec3 cell;
    int axis;                // Of the face.
    float t;                 // Metres along the ray.
    uint plane;              // Word offset of the leaf's plane in the sector, or zero.
    // These two follow from the others and the ray.
    vec3 position;           // Inside the cell, 0 to 1.
    vec3 velocity;           // Of the ray there, in cells per metre.
};
const float sky_distance = 1e30;

Hit no_hit()
{
    return Hit(false, 0, ivec3(0), 0, sky_distance, 0u, vec3(0.0), vec3(0.0));
}
Hit make_hit(int index, ivec3 cell, int axis, float t, uint plane, vec3 direction)
{
    Level level = frame.levels[index];
    Hit hit;
    hit.is_found = true;
    hit.level = index;
    hit.cell = cell;
    hit.axis = axis;
    hit.t = t;
    hit.plane = plane;
    hit.velocity = ray_velocity(direction, t, level.chord) / level.voxel;
    hit.position = clamp(ray_path(direction, t) / level.voxel + level.camera_fraction
        + vec3(level.camera_cell - cell), 0.0, 1.0);
    hit.position[axis] = hit.velocity[axis] < 0.0 ? 1.0 : 0.0;
    return hit;
}

// The plane that the voxel approximates, if any.
Plane hit_plane(Hit hit)
{
    if (hit.plane == 0u) {
        return Plane(vec3(0.0), 0.0);
    }
    uint origin_slot = frame.levels[hit.level].origin_slot;
    return read_plane(Words(read_sector(hit.level, origin_slot, hit.cell).tree), hit.plane);
}

// What the ray through each pixel's centre hit, in 16 bytes: all zero for the sky.
layout(set = 0, binding = 1, rgba32ui) uniform uimage2D hits;

uvec4 packed_hit(Hit hit)
{
    if (!hit.is_found) {
        return uvec4(0u);
    }
    uvec3 cell = uvec3(hit.cell);
    return uvec4(cell.x | cell.y << 14 | uint(hit.level) << 28,
        cell.z | uint(hit.axis) << 14 | 1u << 16, floatBitsToUint(hit.t), hit.plane);
}
Hit unpacked_hit(uvec4 stored, vec3 direction)
{
    if (stored.y == 0u) {
        return no_hit();
    }
    ivec3 cell = ivec3(stored.x & 0x3fffu, stored.x >> 14 & 0x3fffu, stored.y & 0x3fffu);
    return make_hit(int(stored.x >> 28), cell, int(stored.y >> 14 & 3u),
        uintBitsToFloat(stored.z), stored.w, direction);
}
float hit_distance(uvec4 stored)
{
    return stored.y == 0u ? sky_distance : uintBitsToFloat(stored.z);
}
// The plane that the hit face lies in: its level, its axis, and its cell along that.
uvec3 face_plane(uvec4 stored)
{
    uint axis = stored.y >> 14 & 3u;
    uint cell = axis == 0u ? stored.x : axis == 1u ? stored.x >> 14 : stored.y;
    return uvec3(stored.x >> 28, axis, cell & 0x3fffu);
}
#endif
