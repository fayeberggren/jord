// Light on ground with relief that a level leaves out, as its voxels are too large to show it.
//
// Full-size voxels form more and larger side faces the more the ground's slopes differ, and these
// get less light than their tops. The mean over the slopes that are really there therefore is not
// the light of the mean slope. How far they are spread is all that is stored of them.
#ifndef RELIEF_GLSL
#define RELIEF_GLSL
#include "lighting.glsl"

// Four equally likely values with the mean, the mean size, and the mean square of all values that
// are spread like the slopes of hills.
const vec4 slope_spread = vec4(-1.4007, -0.1953, 0.1953, 1.4007);

// How much ground with a normal rises along x and z.
vec2 slope_of(vec3 normal)
{
    return -normal.xz / max(normal.y, 1e-3);
}

// Of the variance of the ground's slopes, the share that is left between rectangles that each have the
// mean slope on them, by the lengths of their sides in full-size voxels. A test measures it on the
// terrain.
const vec2 slopes_lost = vec2(2.7, 0.1);
float slopes_left(vec2 sides)
{
    vec2 share = sides * (4.0 / frame.broadest_waves);
    vec2 more = 1.0 + share * (slopes_lost.x + slopes_lost.y * share * share);
    return inversesqrt(more.x * more.y);
}

// Mean light on the voxels of ground whose slopes along x and z are spread by `roughness` around
// `slope`. Each slope counts as much as the view sees of it. O(slopes), which are 16.
//
// What is seen of a slope's faces is as in `riser_and_joint_share`, with tops as treads, and their
// contact as in `mean_contact_light`, up to a rise of one voxel for each.
float relief_light(vec2 slope, float roughness, vec3 view, vec3 to_sun, float openness)
{
    const float contact = contact_strength / 8.0;
    vec3 light = face_lights(lessThan(view, vec3(0.0)), to_sun, openness);
    float down = max(-view.y, 1e-3);
    vec4 rise_z = slope.y + roughness * slope_spread;
    vec4 size_z = abs(rise_z);
    vec4 seen_z = rise_z * view.z;      // Negative where faces look away and hide others.
    vec4 inverse_z = 1.0 / max(size_z, 1e-6);
    float sum = 0.0;
    float area = 0.0;
    [[unroll]] for (int i = 0; i < 4; ++i) {
        float rise_x = slope.x + roughness * slope_spread[i];
        float size_x = abs(rise_x);
        float seen_x = rise_x * view.x;
        vec4 all_seen = max(down + seen_x + seen_z, 0.0);
        vec4 less = min(vec4(size_x), size_z);

        // At most one side is in sight if any is hidden: x here, or else z.
        bool is_x = seen_x > 0.0;
        vec4 side = is_x ? vec4(seen_x) : max(seen_z, 0.0);
        vec4 hidden = is_x ? max(-seen_z, 0.0) : vec4(-seen_x);
        vec4 of_side = (is_x ? abs(view.x) : abs(view.z)) * less;
        vec4 of_top = down * (is_x ? size_z : vec4(size_x));
        vec4 half_ratio = 0.5 * min(of_side, of_top) / max(max(of_side, of_top), 1e-9);
        vec4 portion = mix(1.0 - half_ratio, half_ratio, lessThan(of_side, of_top));
        side -= min(max(hidden * portion, hidden - down), min(hidden, side));

        vec4 side_x = is_x ? side : vec4(0.0);
        vec4 side_z = is_x ? max(seen_z, 0.0) : side;
        vec4 top = all_seen - side_x - side_z;
        vec4 lights = side_x * light.x * (1.0 - contact * (3.0 + less / max(size_x, 1e-6)))
            + side_z * light.z * (1.0 - contact * (3.0 + less * inverse_z))
            + top * light.y * (1.0 - contact
                * (2.0 * max(vec4(size_x), size_z) + min(size_x + size_z, 1.0)));
        sum += dot(lights, vec4(1.0));
        area += dot(all_seen, vec4(1.0));
    }
    return sum / max(area, 1e-6);
}
#endif
