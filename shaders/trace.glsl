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

// Whether a position relative to the camera, in metres, is in solid ground at the finest
// level that is loaded there. O(levels).
bool is_solid_at(vec3 position)
{
    [[dont_unroll]] for (int index = 0; index < level_count; ++index) {
        if (frame.levels[index].loaded != 0u) {
            Level level = frame.levels[index];
            ivec3 cell = level.camera_cell
                + ivec3(floor(position / level.voxel + level.camera_fraction));
            if (all(greaterThanEqual(cell, level.minimum)) && all(lessThan(cell, level.maximum))) {
                return has_bit(read_leaf(index, level.origin_slot, cell), child_index(cell, 0));
            }
        }
    }
    return false;
}

// Finds the first voxel that is visible along a view ray between two distances from the
// camera, in metres. None lies closer than `start`. While the camera is in solid ground,
// voxels stay invisible until the ray has reached air. `steps` tells how much work it took.
// O(children of any size crossed).
Hit trace(vec3 direction, float start, float limit, out uint steps)
{
    bool starts_inside = results.is_camera_inside != 0u;
    Walk walk;
    walk.is_inside = starts_inside && (start == 0.0 || is_solid_at(ray_path(direction, start)));
    walk.steps = 0u;
    steps = 0u;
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
            if (t >= limit) {
                return no_hit();
            }
            vec3 from = ray_path(direction, t);
            vec3 velocity = ray_velocity(direction, t, level.chord) / level.voxel;
            // Rays only ever bend upwards. Beyond its lowest point, a ray would only come out
            // of the ground where the planet curves away from it, up to hundreds of kilometres
            // away.
            bool is_over = walk.is_inside
                ? max(from.y, last_height) < level.bedrock || direction.y < 0.0 && t > lowest_point
                : from.y > level.summit && velocity.y >= 0.0;
            if (is_over) {
                return no_hit();
            }
            Line line = make_line(level, from, velocity);
            float leave = box_crossing(line, level.minimum, level.maximum).y;
            if (leave <= 0.0) {
                break;
            }
            float end = min(leave, level.chord);
            bool is_found = search(false, vec2(0.0), index, level, line, 0.0, end, starts_inside, walk);
            steps = walk.steps;
            if (is_found) {
                uint plane = walk.shift > 0 ? 0u : plane_offset(walk.sector, walk.brick, walk.cell);
                return make_hit(index, walk.cell, walk.axis, t + walk.entry, plane, direction);
            }
            t += end;
            if (end == leave) {
                break;
            }
        }
    }
    return no_hit();
}
#endif
