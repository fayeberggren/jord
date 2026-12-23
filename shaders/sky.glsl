// What can be seen beyond the voxels: black space with stars, and the bodies around one of them.
#ifndef SKY_GLSL
#define SKY_GLSL
#include "hole.glsl"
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
        vec2 square = vec2(dot(frame.axes[i], along), dot(frame.axes[i], across));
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

// The red, green, and blue light of all galaxies and listed stars in each pixel, in fractions of one.
layout(set = 0, binding = 6, r32ui) uniform uimage2D starlight[3];
const float starlight_scale = 131072.0;
// Leaves a pixel with nothing but the light of galaxies.
void show_glow(ivec2 pixel, vec3 light)
{
    uvec3 amount = uvec3(light * starlight_scale);
    for (int part = 0; part < 3; ++part) {
        imageStore(starlight[part], pixel, uvec4(amount[part]));
    }
}

// How a dot is shown that gives `light` times as much light as the faintest stars to be shown: how
// bright, and how many pixels wide. Bright light never quite reaches white, but makes the dot
// larger, so the image shows both faint and bright ones at once. Match src/sky.rs.
const float starlight_gain = 0.02;
const float widest_dot = 3.0;
const float half_widened = 30.0;
vec2 shown_dot(float light)
{
    light *= starlight_gain;
    return vec2(1.0 - 1.0 / (1.0 + light),
        widest_dot - (widest_dot - 1.0) / (1.0 + light / half_widened));
}
// How much of a pixel a dot covers that is at least one pixel wide, and that far from the pixel's
// middle. All pixels together get the same wherever it is among them, and most of them nothing, so
// it neither flickers nor blurs. O(1).
float dot_coverage(float width, vec2 way)
{
    vec2 overlap = clamp(0.5 * (width + 1.0) - abs(way), 0.0, 1.0);
    return overlap.x * overlap.y;
}
// The light at a pixel with a dot in front of what gives `behind`. O(1).
vec3 light_with_dot(Ball ball, vec2 pixel, vec3 behind)
{
    float coverage = dot_coverage(ball.dot_width, pixel - ball.pixel);
    // A ball smaller than its dot hides only so much of what is behind it.
    float share = min(2.0 * ball.size / ball.dot_width, 1.0);
    vec3 light = ball.dot_light * ball.colour;
    vec3 front = mix(max(behind, light), light, share * share);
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
    // Voxels as wide as a pixel are too wide to show its hills there, but these still have light
    // and dark sides.
    vec3 way = grid_way(up);
    mat3 to_grid = transpose(mat3(way, up, cross(way, up)));
    float light = ball.is_lit == 0.0 ? 0.0
        : relief_light(vec2(0.0), ball.roughness, to_grid * direction, to_grid * ball.sun, 1.0);
    return coverage * vec2(max(ball.glow, ball.is_lit * mean_grain * light), 1.0);
}

// Which pixel shows a direction, for those that are not behind the camera. O(1).
vec2 pixel_of(vec3 direction)
{
    float depth = dot(direction, frame.forward);
    vec2 place = vec2(dot(direction, frame.right), -dot(direction, frame.up))
        / (depth * vec2(dot(frame.right, frame.right), dot(frame.up, frame.up)));
    return depth > 0.0 ? (place * 0.5 + 0.5) * frame.image : vec2(-1e6);
}
// Turns a direction along the axes that count for stars to those of the map. O(1).
vec3 along_map(vec3 ray)
{
    return dot(ray, normalize(frame.star_axes[0])) * normalize(frame.right)
        - dot(ray, normalize(frame.star_axes[1])) * normalize(frame.up)
        + dot(ray, frame.star_axes[2]) * frame.forward;
}

// A number from 0 to 1 for each pixel, such that those of any few next to each other are spread
// evenly. From Jimenez, "Next Generation Post Processing in Call of Duty: Advanced Warfare", 2014.
float scattered(vec2 pixel)
{
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

// The light of everything but the balls at a pixel. O(1).
vec3 light_of_stars(vec2 pixel)
{
    ivec2 place = ivec2(pixel);
    vec3 light = vec3(imageLoad(starlight[0], place).x, imageLoad(starlight[1], place).x,
        imageLoad(starlight[2], place).x) / starlight_scale;
    // By less than one step of a colour, so that slow changes do not show as bands.
    light = encoded(min(light, 1.0)) + (scattered(pixel) - 0.5) / 255.0;
    return decoded(clamp(light, 0.0, 1.0));
}

// The light at a pixel with the black hole and its disc in front of what gives `behind`. O(steps).
vec3 light_with_hole(vec2 pixel, vec3 behind)
{
    // Half of the light of a disc comes from closer than a tenth of its edge, but none is wider.
    float rim = max(frame.hole.shown > 0.0 ? frame.hole.outer : 0.0, 5.0);
    vec3 middle = star_ray(pixel);
    vec3 to_hole = frame.hole.way;
    float distance = frame.hole.distance;
    if (distance > 1.5 * rim && (dot(middle, to_hole) < 0.0
        || length(cross(middle, to_hole)) * distance > 1.2 * rim)) {
        return behind;
    }
    // Four places in the pixel, no two in the same row or column.
    const vec2 places[4] = vec2[](vec2(-0.125, -0.375), vec2(0.375, -0.125), vec2(-0.375, 0.125),
        vec2(0.125, 0.375));
    float left = 0.0;
    vec3 light = vec3(0.0);
    for (int i = 0; i < 4; ++i) {
        Passage passage = pass_hole(star_ray(pixel + places[i]), frame.hole.shown > 0.0);
        light += 0.25 * passage.light;
        left += 0.25 * passage.left;
    }
    return mix(behind * left, behind * left + light, frame.hole.shown);
}

// The colour of the sky in the `direction` of a view ray. O(balls + steps past the black hole).
vec3 sky_colour(vec3 direction)
{
    vec2 pixel = pixel_of(direction);
    vec3 light = light_of_stars(pixel);
    // The hole stands between those balls that are further away and those that are closer.
    bool has_hole = frame.hole.distance > 0.0
        && (frame.hole.ring > 0.0 || frame.hole.distance <= 1.0);
    float to_hole = has_hole ? frame.hole.distance * frame.hole.radius : -1.0;
    vec3 straight = direction;
    vec2 straight_pixel = pixel;
    if (has_hole) {
        vec3 beyond = bent(star_ray(pixel), frame.pixel);
        direction = along_map(beyond);
        pixel = pixel_of(direction);
    }
    for (uint i = 0u; i < frame.ball_count; ++i) {
        Ball ball = frame.balls[i];
        if (to_hole > ball.tangent) {
            light = light_with_hole(straight_pixel, light);
            to_hole = -1.0;
            direction = straight;
            pixel = straight_pixel;
        }
        float depth = dot(direction, frame.forward);
        float roundness = smoothstep(dot_size.x, dot_size.y, ball.size);
        vec3 behind = light;
        if (roundness < 1.0) {
            light = light_with_dot(ball, pixel, behind);
        }
        if (roundness > 0.0) {
            vec2 seen = ball_light(ball, direction, depth);
            light = mix(light, behind * (1.0 - seen.y) + seen.x * ball.colour, roundness);
        }
    }
    if (to_hole > 0.0) {
        light = light_with_hole(straight_pixel, light);
    }
    return light * base_colour();
}
#endif
