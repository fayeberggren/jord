// What voxels are made of: their colour before any light falls on them.
#ifndef MATERIAL_GLSL
#define MATERIAL_GLSL
#include "world.glsl"

// How much darker than its material a voxel can be.
const float grain_strength = 0.15;
const float mean_grain = 1.0 - 0.5 * grain_strength;

vec3 base_colour()
{
    return vec3(1.0);
}

// Brightness of a full-size voxel relative to its material: random, but always the same
// for the same place in the world, which `world_voxel` gives.
float grain(ivec3 voxel)
{
    uvec3 scattered = uvec3(voxel & cell_limit - 1) * uvec3(0x9e3779b1u, 0x85ebca77u, 0xc2b2ae3du);
    uint hash = scattered.x ^ scattered.y ^ scattered.z;
    hash = (hash ^ hash >> 15) * 0x2c1b3c6du;
    hash = (hash ^ hash >> 12) * 0x297a2d39u;
    return 1.0 - grain_strength * float(hash >> 8) * (1.0 / 16777216.0);
}
#endif
