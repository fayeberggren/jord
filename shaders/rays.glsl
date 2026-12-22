// The rays through the image, and the way they take through the world.
//
// The world is flat in logical space and wrapped around the planet when drawn, so a straight
// view ray is a curve in logical space.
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

// Position on a view ray relative to the camera, in logical metres.
vec3 ray_path(vec3 direction, float t)
{
    float centre = frame.planet_radius + frame.camera_height;
    float rise = t * direction.y;
    float radius = centre + rise;
    float y = t * (2.0 * centre * direction.y + t)
        / (sqrt(centre * centre + 2.0 * centre * rise + t * t) + centre);
    // The arc length R * atan(horizontal / radius), as a series.
    float horizontal2 = t * t * dot(direction.xz, direction.xz) / (radius * radius);
    float arc = t * frame.planet_radius / radius
        * (1.0 - horizontal2 * (1.0 / 3.0 - horizontal2 * 0.2));
    return vec3(direction.x * arc, y, direction.z * arc);
}

// The mean change of `ray_path` per metre between `t` and `length` further on.
vec3 ray_velocity(vec3 direction, float t, float length)
{
    return (ray_path(direction, t + length) - ray_path(direction, t)) / length;
}
#endif
