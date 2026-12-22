// What can be seen beyond the loaded levels.
#ifndef SKY_GLSL
#define SKY_GLSL
#include "lighting.glsl"
#include "material.glsl"
#include "world.glsl"

// Light from the planet as a smooth ball, in the `direction` of a view ray. That is what it looks
// like from where voxels as wide as a pixel are too wide to show its hills. O(1).
float ball_light(vec3 direction)
{
    if (frame.ball_radius == 0.0) {
        return 0.0;
    }
    // Metres from the camera to where the ray is closest to the planet's centre: more than along
    // the ball's rim if it meets the ball.
    float along = -direction.y * frame.distance;
    // The way from the centre to there. The ball is round from any distance, so this must not be
    // the small difference of large numbers.
    vec3 aside = vec3(along * direction.x, dot(direction.xz, direction.xz) * frame.distance,
        along * direction.z);
    // How much `along` changes from one pixel to the next, right and up.
    float depth = dot(direction, frame.forward);
    vec2 change = vec2(dot(aside, frame.right), dot(aside, frame.up)) * (2.0 * depth / frame.image);
    float inside = along - frame.ball_tangent;
    float coverage = clamp(inside / max(length(change), 1e-30) + 0.5, 0.0, 1.0);
    if (coverage == 0.0) {
        return 0.0;
    }
    float half_chord = sqrt(max(inside * (along + frame.ball_tangent), 0.0));
    vec3 up = normalize(aside - half_chord * direction);
    float light = face_lights(bvec3(true), vec3(0.0, dot(up, frame.sun), 0.0), 1.0).y;
    return coverage * mean_grain * light;
}

// The colour of the sky in the `direction` of a view ray: black, but for the planet.
vec3 sky_colour(vec3 direction)
{
    return ball_light(direction) * base_colour();
}
#endif
