// What can be seen beyond the voxels: black space with stars, and the bodies around one of them.
#ifndef SKY_GLSL
#define SKY_GLSL
#include "lighting.glsl"
#include "material.glsl"
#include "rays.glsl"
#include "relief.glsl"
#include "world.glsl"

// The way along x of the grid at a place on the planet that lies `up` from its centre, or along
// any other of the grid's four ways there.
//
// The grid covers the sphere without bending angles, and with the symmetry of the cube. Its ways
// are therefore where the sum over the cube's axes of the fourth powers of a complex number is
// real and positive: that of how far each leads along the ground, to one side and to the other.
vec3 grid_way(vec3 up)
{
    vec3 along = normalize(abs(up.y) < 0.9 ? vec3(up.z, 0.0, -up.x) : vec3(0.0, -up.z, up.y));
    vec3 across = cross(up, along);
    vec2 sum = vec2(0.0);
    for (int i = 0; i < 3; ++i) {
        vec2 square = vec2(along[i], across[i]);
        square = product(square, square);
        sum += product(square, square);
    }
    vec2 way = root(root(sum));
    // At the corners of the cube, all ways are alike.
    return normalize(way.x * along + way.y * across + 1e-9 * along);
}

// Balls with a radius of less than the first number of pixels are dots. From the second one on,
// they are balls, and one turns into the other between them.
const vec2 dot_size = vec2(1.0, 3.0);
// The radius of the smallest dot in pixels. Its light stays the same wherever it is among those.
const float least_dot = 0.8;

// The light of all listed stars in each pixel, in fractions of one.
layout(set = 0, binding = 6, r32ui) uniform uimage2D starlight;
const float starlight_scale = 131072.0;

// How bright a dot is shown whose light is that many times as much as that of a star of magnitude
// zero. Dim light grows this much, and bright light never quite reaches white, so the image shows
// both at once.
const float starlight_gain = 20.0;
float shown(float light)
{
    return 1.0 - 1.0 / (1.0 + starlight_gain * light);
}

// How much of a pixel a dot covers. O(1).
float dot_coverage(float radius, vec2 pixel, vec2 place)
{
    return clamp(radius - distance(pixel, place) + 0.5, 0.0, 1.0);
}
// The light at a pixel with a dot in front of what gives `behind`. O(1).
float light_with_dot(Ball ball, vec2 pixel, float behind)
{
    float coverage = dot_coverage(max(ball.size, least_dot), pixel, ball.pixel);
    // A ball smaller than its dot hides only so much of what is behind it.
    float share = min(ball.size / least_dot, 1.0);
    float front = mix(max(behind, ball.dot_light), ball.dot_light, share * share);
    return mix(behind, front, coverage);
}

// How much light a ball that is large enough to be seen as one sends along a view ray, and how much
// of the pixel it covers. `ray` leads one metre ahead. O(1).
vec2 ball_light(Ball ball, vec3 ray)
{
    // In the ball's round space.
    float inverse = 1.0 / length(ball.squeeze * ray);
    vec3 direction = ball.squeeze * ray * inverse;
    // Metres to where the ray is closest to the middle, and the way from the middle to there.
    float along = dot(direction, ball.way);
    vec3 aside = along * direction - ball.way;
    // The square of half the ray's way through the ball. Of two ways to get it, take the one that
    // is no small difference of large numbers: from close by, and from far away.
    float beside = length(aside);
    float square = ball.tangent < ball.radius
        ? (along - ball.tangent) * (along + ball.tangent)
        : (ball.radius - beside) * (ball.radius + beside);
    // How much `along` changes from one pixel to the next, right and down.
    vec3 right = frame.star_axes[0];
    vec2 change = vec2(dot(aside, ball.squeeze * right),
        dot(aside, ball.squeeze * frame.star_axes[1])) * (inverse / dot(right, right));
    float coverage = clamp(0.5 * square / max(along * length(change), 1e-30) + 0.5, 0.0, 1.0);
    if (along <= 0.0 || coverage == 0.0) {
        return vec2(0.0);
    }
    vec3 up = normalize(aside - sqrt(max(square, 0.0)) * direction);
    // Of an irregular one, the ground is no level of the grid.
    vec3 normal = up;
    if (ball.is_irregular != 0.0) {
        normal = up * ball.squeeze;
        up = normalize(up / ball.squeeze);
        direction = normalize(ray);
    }
    // Voxels as wide as a pixel are too wide to show its hills there, but these still have light
    // and dark sides.
    vec3 way = grid_way(up);
    mat3 to_grid = transpose(mat3(way, up, cross(way, up)));
    float light = ball.is_lit == 0.0 ? 0.0 : relief_light(slope_of(to_grid * normal),
        ball.roughness, to_grid * direction, to_grid * ball.sun, 1.0);
    return coverage * vec2(max(ball.glow, ball.is_lit * mean_grain * light), 1.0);
}

// The colour of the sky in the `direction` of a view ray on the map. O(balls).
vec3 sky_colour(vec3 direction)
{
    vec3 ray = vec3(dot(frame.space[0], direction), dot(frame.space[1], direction),
        dot(frame.space[2], direction));
    ray /= dot(ray, frame.star_axes[2]);
    vec2 pixel = 0.5 * frame.image
        + vec2(dot(ray, frame.star_axes[0]), dot(ray, frame.star_axes[1]));
    float light = min(float(imageLoad(starlight, ivec2(pixel)).x) / starlight_scale, 1.0);
    for (uint i = 0u; i < frame.ball_count; ++i) {
        Ball ball = frame.balls[i];
        float roundness = smoothstep(dot_size.x, dot_size.y, ball.size);
        float behind = light;
        if (roundness < 1.0) {
            light = light_with_dot(ball, pixel, behind);
        }
        if (roundness > 0.0) {
            vec2 seen = ball_light(ball, ray);
            light = mix(light, behind * (1.0 - seen.y) + seen.x, roundness);
        }
    }
    return light * base_colour();
}
#endif
