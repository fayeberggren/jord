// How much of the light from all around reaches a place, from what is solid around it.
//
// Around a point on a flat surface, whichever way it faces, exactly half of the space is
// solid. In hollows it is more, on ridges less. That is looked up at every scale, from a
// quarter of a metre to kilometres, in blurred copies of the voxels. What one scale adds
// averages out over a landscape, so nothing shows where the finer ones end.
#ifndef OPENNESS_GLSL
#define OPENNESS_GLSL
#include "world.glsl"

const float openness_strength = 0.45;
const float least_openness = 0.25;       // Keeps deep caves from turning black.
const float greatest_openness = 1.3;
const float cube_edge = 128.0;
const int smallest_texel = 4;            // In full-size voxels.
// A scale fades out over the rest of its reach.
const float full_share_of_reach = 0.7;

layout(set = 0, binding = 2) uniform sampler3D solid_shares[scale_count];

// Openness at a position relative to the camera, in metres. One for flat ground.
// O(scales).
float openness_at(vec3 position)
{
    float distance = max(abs(position.x), max(abs(position.y), abs(position.z)));
    float excess = 0.0;
    for (int i = 0; i < scale_count; ++i) {
        float texel = voxel_edge * float(smallest_texel << i);
        float reach = frame.scales[i].reach * texel;
        if (distance < reach) {
            vec3 place = (frame.scales[i].camera + position / texel) / cube_edge;
            float solid = textureLod(solid_shares[i], place, 0.0).r;
            excess += (2.0 * solid - 1.0) * (1.0 - smoothstep(full_share_of_reach * reach, reach, distance));
        }
    }
    return clamp(exp(-openness_strength * excess), least_openness, greatest_openness);
}
#endif
