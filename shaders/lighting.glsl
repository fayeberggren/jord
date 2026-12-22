// Light that arrives at voxel faces, in linear units from 0 to 1.
#ifndef LIGHTING_GLSL
#define LIGHTING_GLSL
#include "world.glsl"

// How much a face darkens when voxels stand all around it.
const float contact_strength = 0.4;

// Light on faces that look along each axis, up or down it. Direct light depends only on
// the direction. Indirect light comes from all around, so it also depends on `openness`:
// the share of it that the surroundings let through.
vec3 face_lights(bvec3 is_positive, float openness)
{
    vec3 direct = mix(vec3(0.28, 0.0, 0.58), vec3(0.0, 0.30, 0.0), is_positive);
    vec3 indirect = mix(vec3(0.24, 0.14, 0.18), vec3(0.24, 0.35, 0.18), is_positive);
    return direct + indirect * openness;
}

// Darkening of a whole face at `cell` by the eight cells around the one in front of it.
// O(1).
float contact_light(int level, ivec3 cell, int axis, int facing)
{
    int u = axis == 0 ? 1 : 0;
    int v = axis == 2 ? 1 : 2;
    ivec3 front = cell;
    front[axis] += facing;
    uint origin_slot = frame.levels[level].origin_slot;
    // The cells lie in up to 2x2 leaves.
    ivec3 first = front;
    first[u] -= 1;
    first[v] -= 1;
    bool is_split_u = (first[u] & 3) >= 2;
    bool is_split_v = (first[v] & 3) >= 2;
    ivec3 beside_u = first;
    ivec3 beside_v = first;
    beside_u[u] += 2;
    beside_v[v] += 2;
    ivec3 across = beside_u;
    across[v] += 2;
    uvec2 leaves[4];
    Place place = find_place(level, origin_slot, first);
    leaves[0] = leaf_at(place, first);
    leaves[1] = is_split_u ? read_leaf_near(place, first, level, origin_slot, beside_u) : leaves[0];
    leaves[2] = is_split_v ? read_leaf_near(place, first, level, origin_slot, beside_v) : leaves[0];
    leaves[3] = is_split_u && is_split_v ? read_leaf_near(place, first, level, origin_slot, across)
        : is_split_u ? leaves[1] : leaves[2];
    uint count = 0u;
    for (int i = 0; i < 9; ++i) {
        ivec3 around = first;
        around[u] += i % 3;
        around[v] += i / 3;
        int leaf = (around[u] >> 2 != first[u] >> 2 ? 1 : 0)
            + (around[v] >> 2 != first[v] >> 2 ? 2 : 0);
        count += i != 4 && has_bit(leaves[leaf], child_index(around, 0)) ? 1u : 0u;
    }
    return 1.0 - contact_strength / 8.0 * float(count);
}

// Mean of `contact_light` over the voxels that approximate a plane, for the faces that
// look along each axis. A cell around the one in front of a face is solid as often as
// the plane rises between the two; of two opposite cells, only one can be.
vec3 mean_contact_light(vec3 normal)
{
    vec3 size = max(abs(normal), vec3(1e-6));
    vec3 sum = size.yzx + size.zxy;
    vec3 difference = abs(size.yzx - size.zxy);
    vec3 count = min(size.yzx / size, 1.0) + min(size.zxy / size, 1.0)
        + min(sum / size, 1.0) + min(difference / size, 1.0);
    return 1.0 - contact_strength / 8.0 * count;
}
#endif
