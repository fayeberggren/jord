// What can be seen beyond the voxels: black space with a star and the bodies around it.
#ifndef SKY_GLSL
#define SKY_GLSL
#include "lighting.glsl"
#include "material.glsl"
#include "world.glsl"

// Balls with a radius of less than the first number of pixels are dots. From the second one on,
// they are balls, and one turns into the other between them.
const vec2 dot_size = vec2(1.0, 3.0);
// The radius of the smallest dot in pixels. Its light stays the same wherever it is among those.
const float least_dot = 0.8;

// The light at a pixel with a dot in front of what gives `behind`. O(1).
float light_with_dot(Ball ball, vec2 pixel, float behind)
{
    float radius = max(ball.size, least_dot);
    float coverage = clamp(radius - distance(pixel, ball.pixel) + 0.5, 0.0, 1.0);
    // A ball smaller than its dot hides only so much of what is behind it.
    float share = min(ball.size / least_dot, 1.0);
    float front = mix(max(behind, ball.dot_light), ball.dot_light, share * share);
    return mix(behind, front, coverage);
}

// How much light a ball that is large enough to be seen as one sends along a view ray, and how much
// of the pixel it covers. O(1).
vec2 ball_light(Ball ball, vec3 direction, float depth)
{
    // Metres to where the ray is closest to the middle, and the way from the middle to there.
    float along = dot(direction, ball.way);
    vec3 aside = along * direction - ball.way;
    // The square of half the ray's way through the ball. Of two ways to get it, take the one that
    // is no small difference of large numbers: from close by, and from far away.
    float beside = length(aside);
    float square = ball.tangent < ball.radius
        ? (along - ball.tangent) * (along + ball.tangent)
        : (ball.radius - beside) * (ball.radius + beside);
    // How much `along` changes from one pixel to the next, right and up.
    vec2 change = vec2(dot(aside, frame.right), dot(aside, frame.up)) * (2.0 * depth / frame.image);
    float coverage = clamp(0.5 * square / max(along * length(change), 1e-30) + 0.5, 0.0, 1.0);
    if (along <= 0.0 || coverage == 0.0) {
        return vec2(0.0);
    }
    vec3 up = normalize(aside - sqrt(max(square, 0.0)) * direction);
    // That is what a planet looks like from where voxels as wide as a pixel are too wide to show
    // its hills.
    float light = face_lights(bvec3(true), vec3(0.0, dot(up, ball.sun), 0.0), 1.0).y;
    return coverage * vec2(max(ball.glow, ball.is_lit * mean_grain * light), 1.0);
}

// The colour of the sky in the `direction` of a view ray. O(balls).
vec3 sky_colour(vec3 direction)
{
    float depth = dot(direction, frame.forward);
    vec2 place = vec2(dot(direction, frame.right), -dot(direction, frame.up))
        / (depth * vec2(dot(frame.right, frame.right), dot(frame.up, frame.up)));
    vec2 pixel = (place * 0.5 + 0.5) * frame.image;
    float light = 0.0;
    for (uint i = 0u; i < frame.ball_count; ++i) {
        Ball ball = frame.balls[i];
        float roundness = smoothstep(dot_size.x, dot_size.y, ball.size);
        float behind = light;
        if (roundness < 1.0) {
            light = light_with_dot(ball, pixel, behind);
        }
        if (roundness > 0.0) {
            vec2 seen = ball_light(ball, direction, depth);
            light = mix(light, behind * (1.0 - seen.y) + seen.x, roundness);
        }
    }
    return light * base_colour();
}
#endif
