// The rays through the image.
#ifndef RAYS_GLSL
#define RAYS_GLSL
#include "world.glsl"

// Distance to what a ray never meets, in metres.
const float endless = 1e30;

// The ray through a place in the image, in pixels. It reaches one metre deep into the scene, so
// it changes evenly from place to place.
vec3 ray_through(vec2 pixel)
{
    vec2 position = pixel / frame.image * 2.0 - 1.0;
    return frame.forward + position.x * frame.right - position.y * frame.up;
}
vec3 view_ray(vec2 pixel)
{
    return normalize(ray_through(pixel));
}

// Points in a plane are complex numbers.
vec2 product(vec2 a, vec2 b)
{
    return vec2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}
// The square root that lies to the right. Jumps where numbers cross the negative ones.
vec2 root(vec2 a)
{
    float larger = sqrt(0.5 * (length(a) + abs(a.x)));
    float smaller = 0.5 * a.y / max(larger, 1e-30);
    return a.x >= 0.0 ? vec2(larger, smaller) : vec2(abs(smaller), a.y < 0.0 ? -larger : larger);
}
#endif
