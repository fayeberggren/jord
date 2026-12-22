// Finds the first voxel along a view ray.
//
// The ray's curve is followed as straight lines short enough to stay within an eighth of a
// voxel of it. Each level is searched from where the ray leaves the next finer one.
#ifndef TRACE_GLSL
#define TRACE_GLSL
#include "hit.glsl"
#include "rays.glsl"
#include "search.glsl"
#include "world.glsl"

// No ray needs more lines than this to cross a level.
const int line_limit = 128;

// The part of a view ray through a level, from some distance on, that is as good as straight.
struct Stretch {
    vec3 from;               // Relative to the camera, in metres.
    Line line;
    float end;               // Metres along it. Not positive outside the level's box.
    bool is_last;            // It ends where the ray leaves the box.
};
Stretch stretch_at(Level level, vec3 direction, float t)
{
    Stretch stretch;
    stretch.from = ray_path(direction, t);
    stretch.line = make_line(level, stretch.from, ray_velocity(direction, t, level.chord) / level.voxel);
    float leave = box_crossing(stretch.line, level.minimum, level.maximum).y;
    stretch.end = min(leave, level.chord);
    stretch.is_last = leave <= level.chord;
    return stretch;
}

// Finds the first voxel that is visible along a view ray between two distances from the
// camera, in metres. None lies closer than `start`. While the camera is in solid ground,
// voxels stay invisible until the ray has reached air. Finds nothing if that takes more steps
// than are left, of which it keeps count. O(children of any size crossed).
Hit trace(vec3 direction, float start, float limit, inout uint steps_left)
{
    bool starts_inside = results.is_camera_inside != 0u;
    Walk walk;
    walk.is_inside = starts_inside && (start == 0.0 || is_solid_at(ray_path(direction, start)));
    walk.steps_left = steps_left;
    float t = start;
    float lowest_point = -direction.y * (frame.planet_radius + frame.camera_height);
    // How deep the ray is when it leaves the largest box.
    float last_height = walk.is_inside ? ray_path(direction, frame.range).y : 0.0;
    for (int index = 0; index < level_count; ++index) {
        if (frame.levels[index].loaded == 0u) {
            continue;
        }
        Level level = frame.levels[index];
        [[dont_unroll]] for (int i = 0; i < line_limit; ++i) {
            if (t >= limit || walk.steps_left == 0u) {
                return no_hit();
            }
            Stretch stretch = stretch_at(level, direction, t);
            // Rays only ever bend upwards. Beyond its lowest point, a ray would only come out
            // of the ground where the planet curves away from it, up to hundreds of kilometres
            // away.
            float height = stretch.from.y;
            bool is_over = walk.is_inside
                ? max(height, last_height) < level.bedrock || direction.y < 0.0 && t > lowest_point
                : height > level.summit && stretch.line.velocity.y >= 0.0;
            if (is_over) {
                return no_hit();
            }
            if (stretch.end <= 0.0) {
                break;
            }
            Find find;
            bool is_found = search(false, single_ray, index, level, stretch.line, 0.0,
                stretch.end, starts_inside, walk, find);
            steps_left = walk.steps_left;
            if (is_found) {
                return make_hit(index, find.cell, find.axis, t + find.entry, find.plane, direction);
            }
            t += stretch.end;
            if (stretch.is_last) {
                break;
            }
        }
    }
    return no_hit();
}

#endif
